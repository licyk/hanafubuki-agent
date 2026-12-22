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
//!
//! The list is the page's own, laid out to the width it is drawn at
//! ([`layout`]): a row keeps its description beside it where the width has
//! room and puts it under the item where it has not, and scrolls so the
//! highlighted item shows. Hovering highlights; a click toggles on its
//! release over the same row, as a press on Space does, and the wheel moves
//! the highlight three rows a step, as the settings center's own lists do.
//! The colour stages are a page of their own in the settings center's
//! breadcrumbs ([`BottomPaneView::subpage`]), and show the item in the
//! colour the highlight is on before it is chosen.

mod layout;
#[cfg(test)]
mod tests;

use layout::{header_lines, LIST_MIN_ROWS};
use std::cell::{Cell, RefCell};

use hanafubuki_agent_settings_types::{AgentStatusLineOverflow, AgentStatusLinePlace};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget};

use super::items::{StatusLineItem, SurfaceItem};
use super::palette::{self, PaletteColor};
use super::{Appearance, AppearanceEvent};
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{
    menu_surface_inset, menu_surface_padding_height, ActionButtons, BottomPaneView,
    CancellationEvent, FormEvent, FormItem, FormView, ListSelectionView, SelectionItem,
    SelectionViewParams,
};
use crate::footer_hint::{Footer, Hint};
use crate::interaction::Press;
use crate::render::highlight::foreground_for_scopes;
use crate::render::renderable::Renderable;

/// Whether the items take the theme's colours, as one more row of the list.
pub(super) const COLORS_ID: &str = "use-theme-colors";
const COLOUR_FIELD: &str = "color";
const COLOUR_ACTION: &str = "choose-colour";
const SEARCH_PLACEHOLDER: &str = "Type to filter…";
/// The cursor, the marker, the space after each: what comes before an
/// item's id on its row.
pub(super) const ROW_PREFIX_WIDTH: usize = 6;
/// Between the id column and the place, and the place and the description.
pub(super) const COLUMN_GAP: usize = 2;
/// The colour stages' title, as the breadcrumbs name the page.
const COLOUR_TITLE: &str = "Status line colour";
/// The rows a step of the wheel moves, as the settings center's lists do.
const WHEEL_ROWS: usize = 3;
/// The colour stage's preview is indented to the list's rows.
const PREVIEW_INDENT: u16 = 2;

/// The colour an item has in the editor: the theme's, or what the palette
/// gives it, as the setting writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Colour {
    Theme,
    Palette(String),
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) id: String,
    pub(super) description: String,
    pub(super) enabled: bool,
    pub(super) place: AgentStatusLinePlace,
    pub(super) colour: Colour,
    /// An extension's field the catalog no longer offers.
    pub(super) unavailable: bool,
}

/// What the editor is doing besides listing: choosing an item's colour.
pub(super) enum Stage {
    List,
    Colour { list: Box<ListSelectionView> },
    ColourText { form: Box<FormView> },
}

pub(crate) struct StatusLineEditor {
    tx: AppEventSender,
    pub(super) rows: Vec<Row>,
    pub(super) colors: bool,
    overflow: AgentStatusLineOverflow,
    pub(super) selected: usize,
    /// The first list row drawn; moved so the highlighted row shows. Set
    /// while drawing, where the rows the width gives each are known.
    pub(super) scroll_top: Cell<usize>,
    /// Where each drawn list row was drawn, for the pointer.
    pub(super) hits: RefCell<Vec<(Rect, usize)>>,
    /// Where the colour stage's preview line was drawn.
    preview_area: Cell<Rect>,
    /// The row a press began on, so the release over it toggles once.
    press: Press<usize>,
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
            scroll_top: Cell::new(0),
            hits: RefCell::new(Vec::new()),
            preview_area: Cell::new(Rect::default()),
            press: Default::default(),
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
        match &mut self.stage {
            Stage::Colour { list } => {
                list.handle_key_event(key);
                let chosen = list
                    .take_last_selected_index()
                    .and_then(|index| list.selected_item(index))
                    .map(|item| (item.name.clone(), item.is_typed_entry));
                match chosen {
                    Some((_, true)) => {
                        let item = self
                            .selected_row()
                            .map(|row| row.id.clone())
                            .unwrap_or_default();
                        self.stage = Stage::ColourText {
                            form: Box::new(colour_form(&item)),
                        };
                    }
                    Some((colour, false)) => self.colour_chosen(colour),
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

    /// The colour the colour stage's highlight names, and whether it is
    /// one the list offers: `None` on its typed entry, which names none
    /// until the form is filled in.
    fn highlighted_colour(&self, list: &ListSelectionView) -> Option<PaletteColor> {
        list.selected_index()
            .and_then(|index| list.selected_item(index))
            .filter(|item| !item.is_typed_entry)
            .and_then(|item| palette::parse_color(&item.name))
    }

    /// The rows the colour stage's preview takes under the list: the
    /// highlighted item as the footer would draw it, in the colour the
    /// list's highlight is on (the item's own where the highlight is on
    /// the typed entry). Nothing where the width cannot show it.
    fn colour_preview_height(&self, width: u16) -> u16 {
        u16::from(width > PREVIEW_INDENT + 4)
    }

    fn render_colour_preview(&self, area: Rect, list: &ListSelectionView, buf: &mut Buffer) {
        self.preview_area.set(area);
        if area.is_empty() {
            return;
        }
        let Some(row) = self.selected_row() else {
            return;
        };
        let own = match &row.colour {
            Colour::Theme => None,
            Colour::Palette(value) => palette::parse_color(value),
        };
        let colour = self.highlighted_colour(list).or(own);
        let mut spans = vec![format!("  {} ", row.id).dim()];
        spans.extend(
            super::status_line(
                &[row.id.as_str()],
                true,
                &|_| colour.as_ref().and_then(PaletteColor::resolve),
                |item| Some(item.sample().to_string()),
            )
            .unwrap_or_default()
            .into_iter()
            .map(|piece| piece.span),
        );
        Line::from(spans).render(
            Rect {
                width: area.width.saturating_sub(PREVIEW_INDENT),
                x: area.x + PREVIEW_INDENT,
                height: 1,
                ..area
            },
            buf,
        );
    }

    /// The pointer over the list: a click toggles the row under it, on its
    /// release over the row the press began on; a step of the wheel moves
    /// the highlight as that many presses of Down or Up would, so the
    /// window follows it.
    fn list_pointer(&mut self, mouse: MouseEvent) -> Option<KeyEvent> {
        let hit =
            crate::interaction::target_at(&self.hits.borrow(), (mouse.column, mouse.row).into())
                .copied();
        if let Some(code) = match mouse.kind {
            MouseEventKind::ScrollUp if hit.is_some() => Some(KeyCode::Up),
            MouseEventKind::ScrollDown if hit.is_some() => Some(KeyCode::Down),
            _ => None,
        } {
            for _ in 0..WHEEL_ROWS {
                self.handle_list_key(KeyEvent::new(code, KeyModifiers::NONE));
            }
            return None;
        }
        if let Some(key) = self.buttons.key(mouse) {
            return Some(key.into());
        }
        // Hovering changes nothing; the row is highlighted where it is
        // drawn. A click toggles once, on its release over the row it
        // began on.
        match self.press.update(mouse, hit) {
            Some(index) => {
                self.selected = index;
                Some(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
            }
            None => None,
        }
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
    // The typed entry comes first: the list scrolls, and the one way to a
    // colour it does not name must not sit at the end of it.
    let items = std::iter::once(SelectionItem {
        name: "Type a colour…".to_string(),
        description: Some("`#rrggbb`, a name, or `@scope`".to_string()),
        is_typed_entry: true,
        ..Default::default()
    })
    .chain(palette::offered_colors().into_iter().map(|name| {
        let swatch = palette::parse_color(&name).and_then(|colour| colour.resolve());
        SelectionItem {
            swatch,
            name,
            description: None,
            ..Default::default()
        }
    }))
    .collect();
    ListSelectionView::new(
        SelectionViewParams {
            title: Some(COLOUR_TITLE.to_string()),
            subtitle: Some(format!(
                "Which colour for {item}? A name is fixed; @scope follows the theme."
            )),
            items,
            is_searchable: true,
            search_placeholder: Some(SEARCH_PLACEHOLDER.to_string()),
            plain_surface: true,
            ..Default::default()
        },
        tx.clone(),
    )
}

fn colour_form(item: &str) -> FormView {
    FormView::new(
        COLOUR_TITLE,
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
    fn subpage(&self) -> Option<&str> {
        match self.stage {
            Stage::List => None,
            Stage::Colour { .. } | Stage::ColourText { .. } => Some(COLOUR_TITLE),
        }
    }

    fn hover_targets(&self, out: &mut Vec<Rect>) {
        match &self.stage {
            Stage::List => {
                out.extend(self.hits.borrow().iter().map(|(rect, _)| *rect));
                self.buttons.hover_targets(out);
            }
            Stage::Colour { list } => {
                out.push(self.preview_area.get());
                list.hover_targets(out);
            }
            Stage::ColourText { form } => form.hover_targets(out),
        }
    }

    fn pointer_event(&mut self, mouse: MouseEvent) -> Option<KeyEvent> {
        let list = match &mut self.stage {
            Stage::List => return self.list_pointer(mouse),
            Stage::Colour { list } => Some(list.pointer_key(mouse).map(KeyEvent::from)),
            Stage::ColourText { form } => return form.pointer_event(mouse),
        };
        if let Some(key) = list.flatten() {
            return Some(key);
        }
        self.buttons.key(mouse).map(KeyEvent::from)
    }

    fn handle_key_event(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.buttons.cancel();
        self.press.cancel();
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
                menu_surface_padding_height()
                    + self.list_lines(width.saturating_sub(4)).len() as u16
                    + 1
                    + self.preview(width.saturating_sub(6)).len() as u16
                    + self.controls(width).height()
            }
            Stage::Colour { list } => list
                .desired_height(width)
                .saturating_add(self.colour_preview_height(width)),
            Stage::ColourText { form } => form
                .desired_height(width.saturating_sub(4))
                .saturating_add(menu_surface_padding_height()),
        }
    }

    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.hits.borrow_mut().clear();
        match &self.stage {
            Stage::Colour { list } => {
                let preview_height = self.colour_preview_height(area.width);
                let [list_area, preview_area] =
                    Layout::vertical([Constraint::Fill(1), Constraint::Length(preview_height)])
                        .areas(area);
                list.render(list_area, buf);
                self.render_colour_preview(preview_area, list, buf);
            }
            Stage::ColourText { form } => form.render(menu_surface_inset(area), buf),
            Stage::List => {
                let controls = self.controls(area.width);
                let area = self.buttons.render(area, buf, 2, controls);
                let content = menu_surface_inset(area);
                if content.is_empty() {
                    return;
                }
                // The list keeps the title and a few rows; the preview under
                // it is cut to the rows left when the area is shorter than it
                // asks.
                let preview = self.preview(content.width.saturating_sub(2));
                let preview_rows = preview.len().min(usize::from(
                    content
                        .height
                        .saturating_sub(header_lines(content.width).len() as u16 + LIST_MIN_ROWS),
                ));
                let [body, preview_area] = Layout::vertical([
                    Constraint::Fill(1),
                    Constraint::Length(preview_rows as u16),
                ])
                .areas(content);
                self.render_list(body, buf);
                Paragraph::new(preview.into_iter().take(preview_rows).collect::<Vec<_>>()).render(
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
