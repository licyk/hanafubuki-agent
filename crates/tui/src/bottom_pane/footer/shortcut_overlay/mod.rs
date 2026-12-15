// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! One set of active shortcuts drives both the list and the keyboard diagram.
mod keyboard;

use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, ModifierKeyCode};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget};

use super::{FooterProps, FooterTarget};
use crate::footer_hint::{Footer, Hint};
use crate::key_hint::{self, KeyBinding};
use crate::keymap::{self, Action, Binding};
use crate::shortcut_help::{label, Group, Shortcut};
use crate::style::accent_color;
use crate::wrapping::word_wrap_lines;

struct ShortcutGuideKeys {
    view: Option<KeyBinding>,
    layer: Option<KeyBinding>,
}

impl ShortcutGuideKeys {
    fn current(vim: bool) -> Self {
        let keymap = keymap::current();
        let mut free = std::iter::once(KeyCode::Tab)
            .chain((1..=12).map(KeyCode::F))
            .filter(|&code| keymap.available_in_guide(code, vim))
            .map(key_hint::plain);
        Self {
            view: free.next(),
            layer: free.next(),
        }
    }
}

#[derive(Clone, Copy)]
enum ShortcutHint {
    Single(KeyBinding),
    Chord {
        prefix: KeyBinding,
        completion: KeyBinding,
    },
}

impl From<KeyBinding> for ShortcutHint {
    fn from(key: KeyBinding) -> Self {
        Self::Single(key)
    }
}

impl ShortcutHint {
    fn display_label(self) -> String {
        match self {
            Self::Single(key) => label(key),
            Self::Chord { prefix, completion } => {
                format!("{} {}", label(prefix), label(completion))
            }
        }
    }

    fn for_action(action: Action) -> Option<Self> {
        let map = keymap::current();
        map.bindings(action).iter().find_map(|binding| {
            Some(match binding {
                Binding::Key(key) => Self::Single(key.hint()),
                Binding::Chord(prefix, completion) => Self::Chord {
                    prefix: prefix.hint(),
                    completion: completion.hint(),
                },
                Binding::Leader(completion) => Self::Chord {
                    prefix: map.hint(Action::Leader)?,
                    completion: completion.hint(),
                },
            })
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ShortcutView {
    #[default]
    List,
    Keyboard(ModifierLayers),
}

impl ShortcutView {
    pub(crate) fn handle_key(&mut self, event: KeyEvent, props: &FooterProps) -> bool {
        if ShortcutGuideKeys::current(props.vim.is_some())
            .view
            .is_some_and(|key| key.is_press(event))
        {
            if event.kind == KeyEventKind::Press {
                *self = match self {
                    Self::List => Self::Keyboard(ModifierLayers::default()),
                    Self::Keyboard(_) => Self::List,
                };
            }
            return true;
        }
        match self {
            Self::List => false,
            Self::Keyboard(layers) => layers.handle_key(event, props),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ModifierLayers {
    selected: KeyModifiers,
}

impl Default for ModifierLayers {
    fn default() -> Self {
        Self {
            selected: KeyModifiers::NONE,
        }
    }
}

impl ModifierLayers {
    fn active(self) -> KeyModifiers {
        self.selected
    }

    fn lights(self, key: ModifierKeyCode) -> bool {
        use KeyModifiers as M;
        use ModifierKeyCode::*;
        self.selected.contains(match key {
            LeftShift | RightShift => M::SHIFT,
            LeftControl | RightControl => M::CONTROL,
            LeftAlt | RightAlt => M::ALT,
            LeftSuper | RightSuper => M::SUPER,
            LeftHyper | RightHyper => M::HYPER,
            LeftMeta | RightMeta => M::META,
            IsoLevel3Shift | IsoLevel5Shift => return false,
        })
    }

    pub(super) fn handle_key(&mut self, event: KeyEvent, props: &FooterProps) -> bool {
        if !ShortcutGuideKeys::current(props.vim.is_some())
            .layer
            .is_some_and(|key| key.is_press(event))
        {
            return false;
        }
        if event.kind == KeyEventKind::Press {
            self.selected = bindings(props)
                .into_iter()
                .flat_map(|(_, entries)| entries)
                .flat_map(|entry| entry.keys.into_iter().flatten())
                .map(|key| key_position(key).1)
                .filter(|layer| layer.bits() > self.selected.bits())
                .min_by_key(KeyModifiers::bits)
                .unwrap_or(KeyModifiers::NONE);
        }
        true
    }
}

struct Entry {
    keys: [Option<ShortcutHint>; 2],
    action: &'static str,
    callouts: [&'static str; 2],
}

impl Entry {
    fn hint(key: Option<ShortcutHint>, action: &'static str) -> Self {
        Self {
            keys: [key, None],
            action,
            callouts: [action; 2],
        }
    }

    fn key(key: KeyBinding, action: &'static str) -> Self {
        Self::hint(Some(key.into()), action)
    }

    fn pair(action: &'static str, keys: [(KeyBinding, &'static str); 2]) -> Self {
        Self {
            keys: keys.map(|(key, _)| Some(key.into())),
            action,
            callouts: keys.map(|(_, callout)| callout),
        }
    }
}

fn bindings(props: &FooterProps) -> [(&'static str, Vec<Entry>); 3] {
    use KeyCode as K;
    let bound = |action, description| Entry::hint(ShortcutHint::for_action(action), description);
    let mut compose = vec![
        Entry::key(key_hint::plain(K::Char('/')), "Commands"),
        Entry::key(key_hint::plain(K::Char('@')), "Mention files"),
        Entry::key(key_hint::plain(K::Char('!')), "Shell command"),
        Entry::hint(
            newline_key(props)
                .map(Into::into)
                .or_else(|| ShortcutHint::for_action(Action::InsertNewline)),
            "New line",
        ),
        Entry::hint(
            paste_image_key(props)
                .map(Into::into)
                .or_else(|| ShortcutHint::for_action(Action::PasteImage)),
            "Paste image",
        ),
        bound(Action::ExternalEditor, "External editor"),
        bound(Action::HistorySearch, "Search history"),
        bound(Action::HistorySearchForward, "Search forward"),
        bound(Action::Undo, "Undo"),
        bound(Action::Redo, "Redo"),
        bound(Action::Copy, "Copy"),
    ];
    if props.vim.is_some() {
        compose.extend([
            Entry::key(key_hint::plain(K::Esc), "Normal mode"),
            bound(Action::VimEnterInsert, "Insert mode"),
            bound(Action::VimEnterReplaceMode, "Replace mode"),
            bound(Action::VimStartDeleteOperator, "Delete"),
            bound(Action::VimStartYankOperator, "Yank"),
            bound(Action::VimStartChangeOperator, "Change"),
            bound(Action::VimPasteAfter, "Put after"),
            bound(Action::VimUndo, "Undo in Normal"),
            bound(Action::VimRedo, "Redo in Normal"),
            bound(Action::VimRepeatLastChange, "Repeat change"),
            bound(Action::VimSearchForward, "Search draft"),
        ]);
    }
    if !props.second_conversation {
        let edit_previous = ShortcutHint::for_action(Action::EditPrevious).map(|hint| match hint {
            ShortcutHint::Single(key) => ShortcutHint::Chord {
                prefix: key,
                completion: key,
            },
            other => other,
        });
        compose.push(Entry::hint(edit_previous, "Edit last message"));
    }
    let mut session = vec![
        bound(
            Action::Submit,
            if props.task_running {
                "Steer the turn"
            } else {
                "Send message"
            },
        ),
        bound(
            Action::Queue,
            if props.task_running {
                "Queue message"
            } else {
                "Send message"
            },
        ),
    ];
    session.push(bound(Action::ToggleVimMode, "Toggle Vim"));
    if props.task_running {
        session.push(bound(
            Action::EditQueuedMessage,
            "Edit last pending message",
        ));
    }
    if !props.second_conversation {
        session.extend([
            bound(Action::CycleMode, "Change mode"),
            bound(Action::ReasoningDown, "Less reasoning"),
            bound(Action::ReasoningUp, "More reasoning"),
        ]);
    }
    if props.agents_hint {
        session.push(Entry::key(
            key_hint::plain(K::Left),
            "Agents (empty prompt)",
        ));
    }
    session.extend([
        bound(Action::OpenAgents, "Agents"),
        bound(Action::OpenTasks, "Background tasks"),
        bound(Action::FocusActivity, "Inspect activity"),
        bound(Action::ToggleRawOutput, "Toggle raw output"),
        bound(Action::OpenWarnings, "Warnings"),
    ]);
    if let (Some(prev), Some(next)) = (
        keymap::hint(Action::PreviousAgent),
        keymap::hint(Action::NextAgent),
    ) {
        session.push(Entry::pair(
            "Subagents (empty prompt)",
            [(prev, "Previous agent"), (next, "Next agent")],
        ));
    }
    session.push(Entry::key(
        key_hint::ctrl(K::Char('c')),
        if props.task_running {
            "Interrupt"
        } else {
            "Quit"
        },
    ));

    let mut transcript = vec![
        bound(Action::OpenTranscript, "Open transcript"),
        bound(Action::FindTranscript, "Find text"),
        Entry::pair(
            "Scroll",
            [
                (key_hint::plain(K::PageUp), "Page up"),
                (key_hint::plain(K::PageDown), "Page down"),
            ],
        ),
        bound(Action::StartSelection, "Start selection"),
    ];
    if let (Some(top), Some(bottom)) = (
        keymap::hint(Action::TranscriptTop),
        keymap::hint(Action::TranscriptBottom),
    ) {
        transcript.push(Entry::pair(
            "Top / latest",
            [(top, "Top"), (bottom, "Latest")],
        ));
    }
    let shifted = |c| KeyBinding::new(K::Char(c), KeyModifiers::ALT | KeyModifiers::SHIFT);
    let alt_shift = |c| KeyEvent::new(K::Char(c), KeyModifiers::ALT | KeyModifiers::SHIFT);
    if keymap::matches(Action::TranscriptTop, &alt_shift(','))
        && keymap::matches(Action::TranscriptBottom, &alt_shift('.'))
    {
        transcript.push(Entry::pair(
            "Top / latest",
            [(shifted(','), "Top"), (shifted('.'), "Latest")],
        ));
    }
    [
        ("Compose", compose),
        ("Session", session),
        ("Transcript (open first)", transcript),
    ]
}

fn key_position(hint: ShortcutHint) -> (KeyCode, KeyModifiers) {
    let binding = match hint {
        ShortcutHint::Single(key) | ShortcutHint::Chord { prefix: key, .. } => key,
    };
    let (code, modifiers) = binding.parts();
    let (code, modifiers) = key_hint::normalize_key_parts(code, modifiers);
    match code {
        KeyCode::BackTab => (KeyCode::Tab, modifiers | KeyModifiers::SHIFT),
        KeyCode::Char(ch) => keyboard::unshift(ch).map_or((code, modifiers), |base| {
            (KeyCode::Char(base), modifiers | KeyModifiers::SHIFT)
        }),
        _ => (code, modifiers),
    }
}

pub(super) fn keyboard_fits_width(width: u16) -> bool {
    width >= keyboard::WIDTH
}

pub(super) fn lines(props: &FooterProps, width: u16) -> Vec<Line<'static>> {
    guide_lines(props, width, usize::MAX).lines
}

fn add_hint(title: &mut Footer<FooterTarget>, key: Option<KeyBinding>, action: &str, width: u16) {
    if let Some(key) = key {
        title.append(
            &Hint::key(&label(key), action, Some(FooterTarget::Key(key)), 1),
            width,
        );
    }
}

fn guide_lines(props: &FooterProps, width: u16, height: usize) -> Footer<FooterTarget> {
    let view = props.shortcut_view;
    let width_usize = usize::from(width.max(1));
    let mut heading = Line::from("Keyboard shortcuts".bold());
    let footer = footer_lines(width_usize, props.second_conversation);
    let groups = bindings(props);
    let keys = ShortcutGuideKeys::current(props.vim.is_some());

    if let ShortcutView::Keyboard(layers) = view {
        let layer = layers.active();
        let layer_label = if layer.is_empty() {
            "None".into()
        } else {
            [
                ("Shift", KeyModifiers::SHIFT),
                ("Ctrl", KeyModifiers::CONTROL),
                ("Alt", KeyModifiers::ALT),
                ("Super", KeyModifiers::SUPER),
                ("Hyper", KeyModifiers::HYPER),
                ("Meta", KeyModifiers::META),
            ]
            .into_iter()
            .filter_map(|(label, modifier)| layer.contains(modifier).then_some(label))
            .collect::<Vec<_>>()
            .join("+")
        };
        heading.extend(["  Modifiers: ".into(), layer_label.fg(accent_color())]);
    }
    let mut heading = Footer::plain(word_wrap_lines([heading], width_usize));
    if matches!(view, ShortcutView::Keyboard(_)) {
        add_hint(&mut heading, keys.layer, "Change", width);
    }

    if let (ShortcutView::Keyboard(layers), true) = (view, keyboard_fits_width(width)) {
        let layer = layers.active();
        let mut actions = HashMap::<KeyCode, String>::new();
        for entry in groups.iter().flat_map(|(_, entries)| entries) {
            for (hint, action) in entry.keys.into_iter().zip(entry.callouts) {
                let Some(hint) = hint else { continue };
                let (code, modifiers) = key_position(hint);
                if modifiers != layer {
                    continue;
                }
                let action = match hint {
                    ShortcutHint::Single(_) => action.to_owned(),
                    ShortcutHint::Chord { .. } => format!("{action} ({})", hint.display_label()),
                };
                actions
                    .entry(code)
                    .and_modify(|label| {
                        label.push_str(" / ");
                        label.push_str(&action);
                    })
                    .or_insert(action);
            }
        }
        let empty = actions.is_empty();
        let geometry = keyboard::Geometry::for_width(width);
        let geometries = [
            Some(geometry),
            matches!(geometry, keyboard::Geometry::Roomy).then_some(keyboard::Geometry::Compact),
        ];
        for geometry in geometries.into_iter().flatten() {
            let mut actions = actions.clone();
            let Some(diagram) = keyboard::lines(&mut actions, layers, geometry) else {
                continue;
            };
            let mut title = heading.clone();
            add_hint(
                &mut title,
                keys.view,
                if actions.is_empty() {
                    "List"
                } else {
                    "List (more keys)"
                },
                width,
            );
            if !actions.is_empty() && keys.view.is_none() {
                title.lines.push(Line::from("More keys in list".dim()));
            }
            let mut result = title;
            result.lines.extend(diagram);
            if empty {
                result
                    .lines
                    .push(Line::from("No shortcuts in this layer".dim()));
            }
            if result.lines.len() + footer.lines.len() <= height {
                result.stack(footer);
                return result;
            }
        }
    }

    let groups = groups.map(|(title, entries)| {
        let entries = entries
            .into_iter()
            .filter_map(|entry| {
                let keys = entry
                    .keys
                    .into_iter()
                    .flatten()
                    .map(ShortcutHint::display_label)
                    .collect::<Vec<_>>();
                (!keys.is_empty()).then(|| Shortcut {
                    key: keys.join(" / "),
                    action: entry.action,
                })
            })
            .collect();
        Group { title, entries }
    });
    match view {
        ShortcutView::List if keyboard_fits_width(width) => {
            add_hint(&mut heading, keys.view, "Keyboard", width);
        }
        ShortcutView::Keyboard(_) => {
            heading.append(
                &Hint {
                    line: Line::from("Keyboard unavailable".dim()),
                    action: None,
                    priority: 1,
                },
                width,
            );
            add_hint(&mut heading, keys.view, "List", width);
        }
        ShortcutView::List => {}
    }
    let mut result = heading;
    let mut sidebar = Line::from("Open sidebar with ");
    if let Some(key) = keymap::current().primary_label(Action::FocusSidebarTabs) {
        sidebar.push_span(key.fg(accent_color()));
        sidebar.push_span(" or ");
    }
    sidebar.push_span("/sidebar".fg(accent_color()));
    for line in word_wrap_lines([sidebar], width_usize) {
        result.hits.push((
            Rect::new(0, result.height(), line.width() as u16, 1),
            FooterTarget::Command("sidebar"),
        ));
        result.lines.push(line);
    }
    result.lines.push(Line::default());
    result.lines.extend(word_wrap_lines(
        crate::shortcut_help::group_lines(groups, width),
        width_usize,
    ));
    result.lines.push(Line::default());
    result.stack(footer);
    result
}

/// Draws the shortcuts in `area`; cut to its height, the list keeps its
/// footer and says where the rest is.
pub(super) fn render(
    props: &FooterProps<'_>,
    area: Rect,
    buf: &mut Buffer,
    goal: Option<Line<'static>>,
) {
    if area.is_empty() {
        return;
    }
    let mut guide = guide_lines(props, area.width, area.height.into());
    let height = usize::from(area.height);
    if guide.lines.len() > height {
        let mut footer = footer_lines(usize::from(area.width), props.second_conversation);
        footer.truncate(height);
        let body_height = height.saturating_sub(footer.lines.len());
        guide.truncate(body_height.saturating_sub(1));
        if body_height > 0 {
            if props.second_conversation {
                guide.lines.push(Line::from("…".dim()));
            } else {
                let line = Line::from("… more: /keymap".dim());
                guide.hits.push((
                    Rect::new(0, guide.height(), line.width() as u16, 1),
                    FooterTarget::Command("keymap"),
                ));
                guide.lines.push(line);
            }
        }
        guide.stack(footer);
    }
    let mut lines = std::mem::take(&mut guide.lines);
    props.hits.replace(guide.into_hits(area));
    let footer = goal
        .filter(|goal| {
            lines
                .last()
                .is_some_and(|last| last.width() + 2 + goal.width() <= usize::from(area.width))
        })
        .map(|goal| (lines.pop().unwrap_or_default(), goal));
    let footer_y = area.y + lines.len() as u16;
    Paragraph::new(lines).render(area, buf);
    if let Some((footer, goal)) = footer {
        super::render_footer_row(
            Rect {
                y: footer_y,
                height: 1,
                ..area
            },
            buf,
            footer,
            goal,
        );
    }
}

fn footer_lines(width: usize, second: bool) -> Footer<FooterTarget> {
    let mut items = vec![Hint::key(
        "esc",
        "close",
        Some(FooterTarget::Key(key_hint::plain(KeyCode::Esc))),
        9,
    )];
    if !second {
        items.push(Hint {
            line: Line::from(vec!["/keymap".fg(accent_color()), " customize".dim()]),
            action: Some(FooterTarget::Command("keymap")),
            priority: 2,
        });
    }
    Footer::fit(items, width as u16, u16::MAX)
}

/// The key that inserts a new line: Shift+Enter where the terminal reports
/// it, else the first other key.
fn newline_key(props: &FooterProps<'_>) -> Option<KeyBinding> {
    let shift_enter = key_hint::shift(KeyCode::Enter);
    let keys: Vec<KeyBinding> = keymap::current()
        .bindings(Action::InsertNewline)
        .iter()
        .filter_map(|binding| match binding {
            Binding::Key(key) => Some(key.hint()),
            _ => None,
        })
        .collect();
    if props.use_shift_enter_hint && keys.contains(&shift_enter) {
        Some(shift_enter)
    } else {
        keys.iter()
            .copied()
            .find(|key| *key != shift_enter)
            .or_else(|| keys.first().copied())
    }
}

/// The key that pastes an image: Ctrl+Alt+V under WSL where it is bound,
/// else the first.
fn paste_image_key(props: &FooterProps<'_>) -> Option<KeyBinding> {
    let wsl_key = KeyBinding::new(
        KeyCode::Char('v'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    let keys: Vec<KeyBinding> = keymap::current()
        .bindings(Action::PasteImage)
        .iter()
        .filter_map(|binding| match binding {
            Binding::Key(key) => Some(key.hint()),
            _ => None,
        })
        .collect();
    if props.wsl && keys.contains(&wsl_key) {
        Some(wsl_key)
    } else {
        keys.into_iter().next()
    }
}
