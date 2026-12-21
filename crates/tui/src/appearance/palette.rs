//! `/statusline palette`: one item's colour. The item is picked from the
//! status line's own ids or typed in, then the colour from the sixteen ANSI
//! names, a theme scope, or typed as `#rrggbb`. The choice is saved as one
//! `tui.statusLinePalette` entry, `<item>:<color>`.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyEvent;
use ratatui::layout::Rect;

use hanafubuki_agent_settings_types::STATUS_LINE_SCOPES;

use super::items::{StatusLineItem, SurfaceItem};
use super::AppearanceEvent;
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::{
    render_menu_surface, BottomPaneView, CancellationEvent, FormEvent, FormItem, FormView,
    ListSelectionView, SelectionItem, SelectionViewParams,
};
use crate::render::renderable::Renderable;

const TITLE: &str = "Status line palette";
const ITEM: &str = "item";
const COLOR: &str = "color";
const TYPE_ITEM: &str = "type-item";
const TYPE_COLOR: &str = "type-color";

/// The colours a palette entry may name, as `/statusline palette` offers
/// them: the sixteen ANSI names. `#rrggbb` is typed in.
pub(crate) const COLOR_NAMES: &[&str] = &[
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "gray",
    "darkgray",
    "lightred",
    "lightgreen",
    "lightyellow",
    "lightblue",
    "lightmagenta",
    "lightcyan",
    "white",
];

/// A colour the palette offers: an ANSI name or a theme scope, as the
/// setting writes it.
pub(crate) fn offered_colors() -> Vec<String> {
    COLOR_NAMES
        .iter()
        .map(|name| (*name).to_string())
        .chain(STATUS_LINE_SCOPES.iter().map(|scope| format!("@{scope}")))
        .collect()
}

/// A palette entry's colour: one fixed for the terminal, or a theme scope
/// resolved against the theme in use, so it follows a change of theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PaletteColor {
    Fixed(ratatui::style::Color),
    Scope(String),
}

impl PaletteColor {
    /// The colour as the theme in use has it.
    pub(crate) fn resolve(&self) -> Option<ratatui::style::Color> {
        match self {
            Self::Fixed(color) => Some(*color),
            Self::Scope(scope) => {
                crate::render::highlight::foreground_for_scopes(&[scope.as_str()])
            }
        }
    }
}

/// `tui.statusLinePalette`'s entries as a colour per item id, with the
/// entries this interface cannot read: an item it does not know, or a
/// colour that is neither a name, a scope nor `#rrggbb`.
pub(crate) fn parse(
    entries: &[String],
) -> (
    std::collections::BTreeMap<String, PaletteColor>,
    Vec<String>,
) {
    let mut palette = std::collections::BTreeMap::new();
    let mut bad = Vec::new();
    for entry in entries {
        let parsed = entry.rsplit_once(':').and_then(|(id, color)| {
            if StatusLineItem::parse(id).is_none() && !id.contains(':') {
                return None;
            }
            let color = parse_color(color)?;
            Some((id, color))
        });
        match parsed {
            Some((item, color)) => {
                palette.insert(item.to_string(), color);
            }
            None => bad.push(entry.clone()),
        }
    }
    (palette, bad)
}

pub(crate) struct PaletteView {
    tx: AppEventSender,
    /// The palette as it stands, so saving one entry keeps the others.
    current: Vec<String>,
    stage: Stage,
    complete: bool,
}

enum Stage {
    Item(ListSelectionView),
    ItemText(Box<FormView>),
    Color {
        item: String,
        list: ListSelectionView,
    },
    ColorText {
        item: String,
        form: Box<FormView>,
    },
}

impl PaletteView {
    pub(crate) fn new(tx: AppEventSender, current: Vec<String>) -> Self {
        Self {
            current,
            stage: Stage::Item(item_list(tx.clone())),
            tx,
            complete: false,
        }
    }

    fn choose_item(&mut self, item: String) {
        self.stage = Stage::Color {
            list: color_list(&self.tx, &item),
            item,
        };
    }

    fn save(&mut self, item: String, color: String) {
        if parse_color(&color).is_none() {
            if let Stage::ColorText { form, .. } = &mut self.stage {
                form.set_error(COLOR, "A colour is an ANSI name, `#rrggbb`, or `@scope`.");
            }
            return;
        }
        // One entry changes; the others the file has stay as they are.
        let entry = format!("{item}:{color}");
        let mut palette: Vec<String> = self
            .current
            .iter()
            .filter(|entry| entry.rsplit_once(':').is_none_or(|(id, _)| id != item))
            .cloned()
            .collect();
        palette.push(entry);
        self.tx
            .send(AppEvent::Appearance(AppearanceEvent::StatusLine {
                items: None,
                colors: None,
                positions: None,
                overflow: None,
                palette: Some(palette),
                save: true,
            }));
        self.complete = true;
    }
}

fn item_row(item: &StatusLineItem) -> SelectionItem {
    SelectionItem {
        name: item.id().to_string(),
        description: Some(item.description().to_string()),
        ..Default::default()
    }
}

fn typed_item_row() -> SelectionItem {
    SelectionItem {
        name: "Type an id…".to_string(),
        description: Some("An item id this list does not name".to_string()),
        ..Default::default()
    }
}

fn item_list(tx: AppEventSender) -> ListSelectionView {
    let items = StatusLineItem::ALL
        .iter()
        .map(item_row)
        .chain(std::iter::once(typed_item_row()))
        .collect();
    ListSelectionView::new(
        SelectionViewParams {
            title: Some(TITLE.to_string()),
            subtitle: Some("Which item takes a colour?".to_string()),
            items,
            is_searchable: true,
            ..Default::default()
        },
        tx,
    )
}

fn color_row(name: &str) -> SelectionItem {
    SelectionItem {
        name: (*name).to_string(),
        description: None,
        ..Default::default()
    }
}

fn typed_color_row() -> SelectionItem {
    SelectionItem {
        name: "Type a colour…".to_string(),
        description: Some("`#rrggbb`, a name, or `@scope` this list does not have".to_string()),
        ..Default::default()
    }
}

fn color_list(tx: &AppEventSender, item: &str) -> ListSelectionView {
    let colors = offered_colors();
    let items = colors
        .iter()
        .map(|name| color_row(name))
        .chain(std::iter::once(typed_color_row()))
        .collect();
    ListSelectionView::new(
        SelectionViewParams {
            title: Some(TITLE.to_string()),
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

fn item_form(value: &str) -> FormView {
    FormView::new(
        TITLE,
        vec![
            FormItem::text(ITEM, "Item", value).placeholder("model"),
            FormItem::action(TYPE_ITEM, "Choose the colour"),
        ],
    )
    .with_subtitle("An item id: `model`, `context-window` and the like.".to_string())
}

fn color_form(item: &str, value: &str) -> FormView {
    FormView::new(
        TITLE,
        vec![
            FormItem::text(COLOR, "Colour", value).placeholder("#ff8800"),
            FormItem::action(TYPE_COLOR, "Colour this item"),
        ],
    )
    .with_subtitle(format!(
        "The colour for {item}: an ANSI name, `#rrggbb`, or a theme scope as `@entity.name.type`."
    ))
}

impl BottomPaneView for PaletteView {
    fn handle_key_event(&mut self, key: KeyEvent) {
        match &mut self.stage {
            Stage::Item(list) => {
                list.handle_key_event(key);
                let selected = list.take_last_selected_index();
                match selected {
                    Some(index) => match StatusLineItem::ALL.get(index) {
                        Some(item) => {
                            let id = item.id().to_string();
                            self.choose_item(id);
                        }
                        None if index == StatusLineItem::ALL.len() => {
                            self.stage = Stage::ItemText(Box::new(item_form("")));
                        }
                        None => {}
                    },
                    None => self.complete = list.is_complete(),
                }
            }
            Stage::ItemText(form) => match form.handle_key(key) {
                FormEvent::Cancel => self.complete = true,
                FormEvent::Action(_) => {
                    let item = form.text(ITEM).trim().to_ascii_lowercase();
                    if item.is_empty() {
                        form.set_error(ITEM, "Enter the item's id.");
                    } else {
                        self.choose_item(item);
                    }
                }
                FormEvent::None => {}
            },
            Stage::Color { list, item } => {
                list.handle_key_event(key);
                let selected = list.take_last_selected_index();
                let item = item.clone();
                match selected {
                    Some(index) => match offered_colors().get(index) {
                        Some(name) => {
                            let color = name.clone();
                            self.save(item, color);
                        }
                        None if index == offered_colors().len() => {
                            self.stage = Stage::ColorText {
                                form: Box::new(color_form(&item, "")),
                                item,
                            };
                        }
                        None => {}
                    },
                    None => self.complete = list.is_complete(),
                }
            }
            Stage::ColorText { form, item } => {
                let item = item.clone();
                match form.handle_key(key) {
                    FormEvent::Cancel => self.complete = true,
                    FormEvent::Action(_) => {
                        let color = form.text(COLOR).trim().to_ascii_lowercase();
                        if color.is_empty() {
                            form.set_error(COLOR, "Enter the colour.");
                        } else {
                            self.save(item, color);
                        }
                    }
                    FormEvent::None => {}
                }
            }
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

impl Renderable for PaletteView {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        let content = render_menu_surface(area, buf);
        match &self.stage {
            Stage::Item(list) | Stage::Color { list, .. } => list.render(content, buf),
            Stage::ItemText(form) | Stage::ColorText { form, .. } => form.render(content, buf),
        }
    }

    fn desired_height(&self, width: u16) -> u16 {
        match &self.stage {
            Stage::Item(list) | Stage::Color { list, .. } => list.desired_height(width),
            Stage::ItemText(form) | Stage::ColorText { form, .. } => form.desired_height(width),
        }
    }
}

/// The colour `value` names: one of the sixteen ANSI names, `#rrggbb`, or a
/// theme scope as `@scope`; `None` for anything else, which the caller warns
/// of and leaves to the theme.
pub(super) fn parse_color(value: &str) -> Option<PaletteColor> {
    if let Some(scope) = value.strip_prefix('@') {
        return (!scope.is_empty()).then(|| PaletteColor::Scope(scope.to_string()));
    }
    parse_fixed_color(value).map(PaletteColor::Fixed)
}

/// The fixed colour `value` names: one of the sixteen ANSI names, or
/// `#rrggbb`; `None` for anything else.
fn parse_fixed_color(value: &str) -> Option<ratatui::style::Color> {
    use ratatui::style::Color;
    let named = match value.to_ascii_lowercase().as_str() {
        "black" => Color::Black,
        "red" => Color::Red,
        "green" => Color::Green,
        "yellow" => Color::Yellow,
        "blue" => Color::Blue,
        "magenta" => Color::Magenta,
        "cyan" => Color::Cyan,
        "gray" | "grey" => Color::Gray,
        "darkgray" | "darkgrey" => Color::DarkGray,
        "lightred" => Color::LightRed,
        "lightgreen" => Color::LightGreen,
        "lightyellow" => Color::LightYellow,
        "lightblue" => Color::LightBlue,
        "lightmagenta" => Color::LightMagenta,
        "lightcyan" => Color::LightCyan,
        "white" => Color::White,
        hex => {
            let digits = hex.strip_prefix('#')?;
            if digits.len() != 6 || !digits.chars().all(|digit| digit.is_ascii_hexdigit()) {
                return None;
            }
            let byte = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
            return Some(Color::Rgb(byte(0)?, byte(2)?, byte(4)?));
        }
    };
    Some(named)
}
