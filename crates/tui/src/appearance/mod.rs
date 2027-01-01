// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What `/theme`, `/statusline` and `/title` set: the syntax theme's name,
//! the status line under the composer and the terminal's title, each a
//! list of items ([`items`]) filled from what the chat knows of the
//! session ([`SurfaceValues`]).
//!
//! The lists start as `[tui]` has them; a command's arguments change them
//! for this run only, and a setup view saves them (Codex's
//! `chatwidget/status_surfaces.rs` and `status_surface_commands.rs`).

pub(crate) mod editor;
pub(crate) mod items;
pub(crate) mod palette;
pub(crate) mod setup;
pub(crate) mod terminal_title;
pub(crate) mod theme_picker;
pub(crate) mod values;

use std::ops::Range;
use std::time::Instant;

use hanafubuki_agent_settings_types::{
    AgentStatusLineOverflow, AgentStatusLinePlace, AgentTuiPreferences,
};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::agent_bridge::SessionStatus;
use crate::bottom_pane::footer::FooterTarget;
use crate::render::highlight::foreground_for_scopes;
use crate::update_notice::TuiUpdateNotice;
use items::{parse_items, StatusLineItem, SurfaceItem, TerminalTitleItem};

const STATUS_LINE_SEPARATOR: &str = " · ";
pub(crate) const APP_NAME: &str = "hanafubuki-agent";
/// Braille dots, one frame per tenth of a second.
const SPINNER_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
pub(crate) const SPINNER_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// What a command or a setup view changed, for the app to apply and, when
/// `save` says so, to write into `[tui]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppearanceEvent {
    /// `/theme` chose a theme, which is already the one in use.
    ThemeSaved(String),
    StatusLine {
        items: Option<Vec<String>>,
        colors: Option<bool>,
        /// `tui.statusLinePosition.<item>` as the setup view set them.
        positions: Option<std::collections::BTreeMap<String, AgentStatusLinePlace>>,
        /// `tui.statusLineOverflow`, when the view changed it.
        overflow: Option<AgentStatusLineOverflow>,
        /// `tui.statusLinePalette` as the palette view set it, each entry
        /// `id:color`; `None` leaves it as it was.
        palette: Option<Vec<String>>,
        save: bool,
    },
    TerminalTitle {
        items: Vec<TerminalTitleItem>,
        save: bool,
    },
    /// The title setup shows `Some` items in the title while it is open;
    /// `None` puts the title's own items back.
    PreviewTerminalTitle(Option<Vec<TerminalTitleItem>>),
    /// Set or clear the session header's update notice.
    UpdateNotice(Option<TuiUpdateNotice>),
}

/// What a click on a status line item opens: the counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SideItem {
    Terminals,
    Agents,
    Warnings,
}

/// One piece of the status line as drawn: its text and style, and what a
/// click on it opens (`None` for an item that opens nothing). The separator
/// before an item is part of its piece, so a wrapped row never starts with
/// one; `target_from` is where in the piece's text, in bytes, the item's own
/// text starts, and the click box begins there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StatusSpan {
    pub(crate) span: Span<'static>,
    pub(crate) target: Option<FooterTarget>,
    pub(crate) target_from: usize,
}

impl StatusSpan {
    /// A piece nothing opens.
    pub(crate) fn plain(span: Span<'static>) -> Self {
        Self {
            span,
            target: None,
            target_from: 0,
        }
    }

    /// Puts `text` before the piece, before what a click on it opens.
    pub(crate) fn prepend(&mut self, text: &str) {
        self.span.content = format!("{text}{}", self.span.content).into();
        self.target_from += text.len();
    }

    /// An item's text in `style`, after the separator `before` when it is
    /// not the first, opening `target` when clicked.
    pub(crate) fn item(
        before: bool,
        text: String,
        style: Style,
        target: Option<FooterTarget>,
    ) -> Self {
        let separator = if before { STATUS_LINE_SEPARATOR } else { "" };
        Self {
            span: Span::styled(format!("{separator}{text}"), style),
            target,
            target_from: separator.len(),
        }
    }
}

impl From<Span<'static>> for StatusSpan {
    fn from(span: Span<'static>) -> Self {
        Self::plain(span)
    }
}

/// One side of a status row: its pieces, empty when nothing is to show.
pub(crate) type StatusPieces = Vec<StatusSpan>;

/// One status row as laid out: its pieces, in order. The footer lays the
/// session's rows out with it, and `/statusline`'s preview the samples.
#[derive(Clone)]
pub(crate) struct PlacedRow {
    pub(crate) pieces: StatusPieces,
}

impl PlacedRow {
    pub(crate) fn width(&self) -> usize {
        pieces_width(&self.pieces)
    }

    /// Where in the row's text each piece with a target sits, in columns:
    /// the piece's own text, after the separator it may carry.
    pub(crate) fn targets(&self) -> Vec<(Range<usize>, FooterTarget)> {
        let mut at = 0;
        let mut placed = Vec::new();
        for piece in &self.pieces {
            let width = piece.span.content.width();
            if let Some(target) = piece.target {
                let from = piece.span.content[..piece.target_from].width();
                placed.push((at + from..at + width, target));
            }
            at += width;
        }
        placed
    }
}

/// A row wider than `width` as the rows it takes, broken at its pieces'
/// edges so no item is cut; a piece wider than the row has a row of its own.
/// A piece carrying a separator starts the row without it.
pub(crate) fn wrap_pieces(row: PlacedRow, width: usize) -> Vec<PlacedRow> {
    let mut rows = Vec::new();
    let mut pieces: StatusPieces = Vec::new();
    let mut at = 0;
    for mut piece in row.pieces {
        if at > 0 && at + piece.span.content.width() > width {
            rows.push(PlacedRow {
                pieces: std::mem::take(&mut pieces),
            });
            at = 0;
            // The separator belonged to the row before.
            if piece.target_from > 0 {
                let text = piece.span.content[piece.target_from..].to_string();
                piece.span.content = text.into();
                piece.target_from = 0;
            }
        }
        at += piece.span.content.width();
        pieces.push(piece);
    }
    if !pieces.is_empty() {
        rows.push(PlacedRow { pieces });
    }
    rows
}

/// The columns the pieces take together.
pub(crate) fn pieces_width(pieces: &[StatusSpan]) -> usize {
    pieces.iter().map(|piece| piece.span.content.width()).sum()
}

/// A row of the status line: its left side, and what sits at its right
/// edge, which may be nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StatusRow {
    pub(crate) left: StatusPieces,
    pub(crate) right: Option<StatusPieces>,
}

/// The settings and what they show.
#[derive(Clone)]
pub(crate) struct Appearance {
    /// `tui.theme` as saved, which `/theme` marks.
    theme: Option<String>,
    status_line: Vec<String>,
    /// Where each item sits; an item without an entry is on the left of the
    /// first row.
    positions: std::collections::BTreeMap<String, AgentStatusLinePlace>,
    overflow: AgentStatusLineOverflow,
    status_line_colors: bool,
    /// The colour `tui.statusLinePalette` gives an item, by its id.
    palette: std::collections::BTreeMap<String, palette::PaletteColor>,
    /// The palette's entries as written, for the palette view to change one
    /// and keep the others.
    palette_entries: Vec<String>,
    terminal_title: Vec<TerminalTitleItem>,
    title_preview: Option<Vec<TerminalTitleItem>>,
    values: SurfaceValues,
    update_notice: Option<TuiUpdateNotice>,
}

/// What the items show: the session's status, and what the chat knows.
#[derive(Clone, Debug, Default)]
pub(crate) struct SurfaceValues {
    pub(crate) directory: String,
    /// The model of the session, or of the next one.
    pub(crate) model: String,
    pub(crate) status: Option<SessionStatus>,
    pub(crate) task_running: bool,
    /// Whether the session is in Plan mode; the `plan` item shows only then.
    pub(crate) plan_mode: bool,
    /// The warnings `/warnings` would list, those dismissed left out. The
    /// Agent's own are known only when it is asked, so this is as fresh as
    /// the last listing.
    pub(crate) warnings: usize,
    /// The last response's output speed, output tokens per second of
    /// generation (from the first output token to the message's end).
    pub(crate) token_speed: Option<f64>,
}

impl Appearance {
    /// The settings `preferences` hold; with the warnings for the items
    /// they name that this interface does not know.
    pub(crate) fn new(preferences: &AgentTuiPreferences, directory: String) -> (Self, Vec<String>) {
        // An item may carry its place after a colon (`model:right-2`), which
        // the one setting then holds beside the id. An extension's id has a
        // colon of its own (`pkg@local:guide`), so the place is the part
        // after the last colon only when that part names one.
        let mut ids = Vec::new();
        let mut places = Vec::new();
        let mut bad_places = Vec::new();
        for entry in &preferences.status_line {
            if let Some(item) = StatusLineItem::parse(entry) {
                ids.push(item.id().to_string());
                continue;
            }
            match entry.rsplit_once(':') {
                Some((id, place)) => match AgentStatusLinePlace::parse(place) {
                    Some(place) if StatusLineItem::parse(id).is_some() || id.contains(':') => {
                        ids.push(id.to_string());
                        places.push((id.to_string(), place));
                    }
                    // A known item with a place that does not parse: the
                    // entry is ignored whole, and said so.
                    Some(_) | None if StatusLineItem::parse(id).is_some() => {
                        bad_places.push(entry.clone())
                    }
                    Some(_) | None => ids.push(entry.clone()),
                },
                None => ids.push(entry.clone()),
            }
        }
        let mut status_line = Vec::new();
        let mut unknown_status = Vec::new();
        for id in ids {
            if StatusLineItem::parse(&id).is_some() || id.contains(':') {
                if !status_line.contains(&id) {
                    status_line.push(id);
                }
            } else {
                unknown_status.push(id);
            }
        }
        let (terminal_title, unknown_title) = parse_items(&preferences.terminal_title);
        let mut warnings = Vec::new();
        if !bad_places.is_empty() {
            warnings.push(format!(
                "tui.statusLine: {} is not `id` or `id:left-1`, `id:left-2`, `id:right-1`, \
                 `id:right-2`; it is ignored.",
                bad_places.join(", ")
            ));
        }
        if !unknown_status.is_empty() {
            warnings.push(unknown_items_warning("tui.statusLine", &unknown_status));
        }
        if !unknown_title.is_empty() {
            warnings.push(unknown_items_warning("tui.terminalTitle", &unknown_title));
        }
        let mut positions = std::collections::BTreeMap::new();
        for (item, place) in places {
            positions.insert(item, place);
        }
        // `tui.statusLinePalette`: each entry `id:color`. An item the
        // interface does not know, or a colour it cannot read, is left to
        // the theme with a warning.
        let (palette, bad_palette) = palette::parse(&preferences.status_line_palette);
        if !bad_palette.is_empty() {
            warnings.push(format!(
                "tui.statusLinePalette: {} is not `id:color` (a name like cyan or #rrggbb); it is ignored.",
                bad_palette.join(", ")
            ));
        }
        let appearance = Self {
            theme: preferences.theme.clone(),
            status_line,
            positions,
            overflow: preferences.status_line_overflow,
            status_line_colors: preferences.status_line_colors,
            palette,
            palette_entries: preferences.status_line_palette.clone(),
            terminal_title,
            title_preview: None,
            values: SurfaceValues {
                directory,
                ..SurfaceValues::default()
            },
            update_notice: None,
        };
        (appearance, warnings)
    }

    /// The settings `preferences` hold in place of these; what the items
    /// show and the update notice are kept, and the unknown items were
    /// warned of at start.
    pub(crate) fn adopt(&mut self, preferences: &AgentTuiPreferences) {
        let (adopted, _) = Self::new(preferences, String::new());
        *self = Self {
            values: std::mem::take(&mut self.values),
            update_notice: self.update_notice.take(),
            ..adopted
        };
    }

    pub(crate) fn theme(&self) -> Option<&str> {
        self.theme.as_deref()
    }

    pub(crate) fn status_line_items(&self) -> &[String] {
        &self.status_line
    }

    pub(crate) fn status_line_colors(&self) -> bool {
        self.status_line_colors
    }

    /// The palette's entries as written, `id:color` each.
    pub(crate) fn palette_entries(&self) -> &[String] {
        &self.palette_entries
    }

    /// The first row's left side as one line, for the tests' assertions;
    /// `None` with nothing to show.
    #[cfg(test)]
    pub(crate) fn status_line(&self) -> Option<Line<'static>> {
        self.status_rows()
            .first()
            .and_then(|row| (!row.left.is_empty()).then(|| pieces_line(&row.left)))
    }

    pub(crate) fn terminal_title_items(&self) -> &[TerminalTitleItem] {
        &self.terminal_title
    }

    pub(crate) fn update_notice(&self) -> Option<&TuiUpdateNotice> {
        self.update_notice.as_ref()
    }

    pub(crate) fn values(&self) -> &SurfaceValues {
        &self.values
    }

    pub(crate) fn values_mut(&mut self) -> &mut SurfaceValues {
        &mut self.values
    }

    pub(crate) fn apply(&mut self, event: AppearanceEvent) {
        match event {
            AppearanceEvent::ThemeSaved(name) => self.theme = Some(name),
            AppearanceEvent::StatusLine {
                items,
                colors,
                positions,
                overflow,
                palette,
                ..
            } => {
                if let Some(items) = items {
                    self.status_line = items;
                }
                if let Some(colors) = colors {
                    self.status_line_colors = colors;
                }
                if let Some(positions) = positions {
                    self.positions = positions;
                }
                if let Some(overflow) = overflow {
                    self.overflow = overflow;
                }
                if let Some(palette) = palette {
                    self.palette = palette::parse(&palette).0;
                    self.palette_entries = palette;
                }
            }
            AppearanceEvent::TerminalTitle { items, .. } => {
                self.terminal_title = items;
                self.title_preview = None;
            }
            AppearanceEvent::PreviewTerminalTitle(items) => self.title_preview = items,
            AppearanceEvent::UpdateNotice(notice) => self.update_notice = notice,
        }
    }

    /// The items placed at `place`, in the order `tui.statusLine` holds.
    fn placed(&self, place: AgentStatusLinePlace) -> Vec<&str> {
        self.status_line
            .iter()
            .map(String::as_str)
            .filter(|item| self.place_of(item) == place)
            .collect()
    }

    /// Where `item` sits: the place its `tui.statusLine` entry names, or the
    /// left of the first row.
    fn place_of(&self, item: &str) -> AgentStatusLinePlace {
        self.positions.get(item).copied().unwrap_or_default()
    }

    /// How many rows the status line needs: the highest row an item sits on,
    /// never more than the rows a place may name.
    pub(crate) fn rows(&self) -> u8 {
        self.status_line
            .iter()
            .map(|item| self.place_of(item).row)
            .max()
            .unwrap_or(1)
            .min(hanafubuki_agent_settings_types::STATUS_LINE_ROWS)
    }

    /// What the footer does when a row does not fit beside the counts.
    pub(crate) fn overflow(&self) -> crate::bottom_pane::Overflow {
        match self.overflow {
            AgentStatusLineOverflow::WrapLeft => crate::bottom_pane::Overflow::WrapLeft,
            AgentStatusLineOverflow::WrapAll => crate::bottom_pane::Overflow::WrapAll,
            AgentStatusLineOverflow::Truncate => crate::bottom_pane::Overflow::Truncate,
        }
    }

    /// Where the item with `id` sits, `left-1` and the like; `None` for the
    /// items that are not the status line's.
    pub(crate) fn place_label(&self, id: &str) -> Option<String> {
        (StatusLineItem::parse(id).is_some() || id.contains(':')).then(|| self.place_of(id).value())
    }

    /// The overflow rule as its setting writes it.
    pub(crate) fn overflow_setting(&self) -> AgentStatusLineOverflow {
        self.overflow
    }

    /// The pieces at `place`, in the order of `tui.statusLine`, coloured and
    /// with their click targets; empty when no item there has a value.
    fn pieces_at(&self, place: AgentStatusLinePlace) -> StatusPieces {
        status_line(
            &self.placed(place),
            self.status_line_colors,
            &|id| {
                self.palette
                    .get(id)
                    .and_then(palette::PaletteColor::resolve)
            },
            |item| self.values.status_value(item),
        )
        .unwrap_or_default()
    }

    /// The status rows under the composer, from the first, each with its left
    /// side and what sits at its right. The first row starts with the
    /// session's label, before its items.
    pub(crate) fn status_rows(&self) -> Vec<StatusRow> {
        (1..=self.rows())
            .map(|row| {
                let mut left = self.pieces_at(AgentStatusLinePlace { row, right: false });
                if row == 1 {
                    if let Some(status) = &self.values.status {
                        let label =
                            crate::text_formatting::strip_terminal_controls(&status.agent_label);
                        let label = if self.status_line_colors {
                            Span::raw(label)
                        } else {
                            Span::raw(label).dim()
                        };
                        let mut pieces = vec![StatusSpan::plain(label)];
                        if let Some(first) = left.first_mut() {
                            first.prepend(STATUS_LINE_SEPARATOR);
                        }
                        pieces.append(&mut left);
                        left = pieces;
                    }
                }
                StatusRow {
                    left,
                    right: non_empty(self.pieces_at(AgentStatusLinePlace { row, right: true })),
                }
            })
            .collect()
    }

    /// The terminal's title at `now` (the spinner's frame); empty with no
    /// item to show.
    pub(crate) fn terminal_title(&self, now: Instant) -> String {
        let items = self.title_preview.as_ref().unwrap_or(&self.terminal_title);
        terminal_title_text(items, |item| self.values.title_value(item, now))
    }

    /// Whether the title changes with time now.
    pub(crate) fn title_is_animated(&self) -> bool {
        let items = self.title_preview.as_ref().unwrap_or(&self.terminal_title);
        self.values.task_running && items.contains(&TerminalTitleItem::Activity)
    }
}

/// The pieces as one line, for a preview.
pub(crate) fn pieces_line(pieces: &[StatusSpan]) -> Line<'static> {
    Line::from(
        pieces
            .iter()
            .map(|piece| piece.span.clone())
            .collect::<Vec<_>>(),
    )
}

/// The pieces as what the footer draws, `None` when there are none.
fn non_empty(pieces: StatusPieces) -> Option<StatusPieces> {
    (!pieces.is_empty()).then_some(pieces)
}

/// The items with a value, joined; in the colours `palette` gives them, else
/// the theme's, or dimmed without `colors`. The counts carry what a click on
/// them opens.
pub(crate) fn status_source(id: &str) -> Option<StatusLineItem> {
    use hanafubuki_agent_app_server_protocol::extensions::StatusField;
    StatusLineItem::parse(id).or_else(|| match crate::commands::directory::status_field(id)? {
        StatusField::Model => Some(StatusLineItem::Model),
        StatusField::CurrentDir => Some(StatusLineItem::CurrentDir),
        StatusField::Unknown => None,
    })
}

pub(crate) fn status_line(
    items: &[&str],
    colors: bool,
    palette: &impl Fn(&str) -> Option<ratatui::style::Color>,
    value: impl Fn(StatusLineItem) -> Option<String>,
) -> Option<StatusPieces> {
    let mut pieces = Vec::new();
    for &id in items {
        let Some(item) = status_source(id) else {
            continue;
        };
        let Some(text) = value(item) else {
            continue;
        };
        let style = if colors {
            let (scopes, fallback) = item.accent();
            let color = palette(id)
                .or_else(|| foreground_for_scopes(scopes))
                .unwrap_or(fallback);
            Style::default().fg(color)
        } else {
            Style::default().dim()
        };
        pieces.push(StatusSpan::item(
            !pieces.is_empty(),
            text,
            style,
            item.target().map(FooterTarget::Count),
        ));
    }
    for widget in crate::commands::status_widgets::widgets() {
        let label = match &widget.label {
            Some(prefix) if !prefix.trim().is_empty() => format!("{prefix}: {}", widget.text),
            _ => widget.text.clone(),
        };
        if label.trim().is_empty() {
            continue;
        }
        let style = widget_tone_style(colors, widget.tone);
        pieces.push(StatusSpan::item(!pieces.is_empty(), label, style, None));
    }
    (!pieces.is_empty()).then_some(pieces)
}

fn widget_tone_style(
    colors: bool,
    tone: Option<hanafubuki_agent_app_server_protocol::extensions::StatusTone>,
) -> Style {
    use hanafubuki_agent_app_server_protocol::extensions::StatusTone;
    if !colors {
        return Style::default().dim();
    }
    match tone {
        Some(StatusTone::Success) => Style::default().fg(ratatui::style::Color::Green),
        Some(StatusTone::Warning) => Style::default().fg(ratatui::style::Color::Yellow),
        Some(StatusTone::Error) => Style::default().fg(ratatui::style::Color::Red),
        Some(StatusTone::Accent) => Style::default().fg(ratatui::style::Color::Cyan),
        _ => Style::default().dim(),
    }
}

/// The items with a value, joined as a title.
pub(crate) fn terminal_title_text(
    items: &[TerminalTitleItem],
    value: impl Fn(TerminalTitleItem) -> Option<String>,
) -> String {
    let mut title = String::new();
    let mut previous = None;
    for item in items {
        let Some(text) = value(*item) else {
            continue;
        };
        title.push_str(item.separator_after(previous));
        title.push_str(&text);
        previous = Some(*item);
    }
    title
}

pub(crate) fn spinner_frame(now: Instant) -> &'static str {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let start = *START.get_or_init(|| now);
    let tick = now.saturating_duration_since(start).as_millis() / SPINNER_INTERVAL.as_millis();
    SPINNER_FRAMES[(tick % SPINNER_FRAMES.len() as u128) as usize]
}

/// The directory with the home directory written `~`.
pub(crate) fn display_directory(directory: &str) -> String {
    let home = std::env::home_dir().map(|home| home.display().to_string());
    match home
        .as_deref()
        .and_then(|home| directory.strip_prefix(home))
    {
        Some(rest) if rest.is_empty() || rest.starts_with(std::path::MAIN_SEPARATOR) => {
            format!("~{rest}")
        }
        _ => directory.to_string(),
    }
}

fn unknown_items_warning(key: &str, ids: &[String]) -> String {
    format!(
        "{key} names items this interface does not know, which are left out: {}",
        ids.join(", ")
    )
}

/// The ids of `T` for a usage message.
pub(crate) fn known_ids<T: SurfaceItem>() -> String {
    T::ALL
        .iter()
        .map(|item| item.id())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests;
