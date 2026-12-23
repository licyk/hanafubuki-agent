//! `[tui]`: the terminal interface's preferences, read only by the
//! standalone Agent's interface and written by its commands (`/tui`,
//! `/raw`, `/theme`, `/statusline`, `/title`, `/keymap`, `/presets`,
//! `/config`) or `config set tui.<key>`. Each key decodes on its own; an
//! unknown one is kept in the file and ignored. The items of the status
//! line and the terminal title, and the keymap's contexts, actions and keys,
//! are kept as the strings the interface names them by; it warns of the
//! ones it does not know. The keymap and the presets decode entry by entry
//! and merge over the layer below.

use hanafubuki_agent_foundation::settings::{
    SettingApply, SettingChoice, SettingKind, SettingSpec,
};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::fields::{FieldRead, Fields};
use crate::sections::{described, no_rule, SettingsGroup, SettingsRead, SettingsSection};

const TUI: &str = "tui";

/// The status line's item ids, as the interface offers them.
const STATUS_LINE_ITEMS: &[&str] = &[
    "model",
    "model-with-reasoning",
    "terminals",
    "agents",
    "warnings",
    "reasoning",
    "current-dir",
    "git-branch",
    "context-remaining",
    "context-used",
    "context-window",
    "context-used-tokens",
    "context-left-tokens",
    "cache-hit-rate",
    "cache-hit-tokens",
    "cache-miss-tokens",
    "used-tokens",
    "total-input-tokens",
    "total-output-tokens",
    "token-speed",
    "session-id",
    "session-title",
    "task-progress",
    "permission-mode",
    "plan",
    "goal",
    "compression",
    "role",
    "advisor",
];

/// The colours a palette entry may name: the sixteen ANSI names.
const STATUS_LINE_COLORS: &[&str] = &[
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

pub use hanafubuki_agent_settings_types::{
    AgentAgentsGrouping, AgentAlternateScreen, AgentCopyOnSelect, AgentMouseScrollSpeed,
    AgentResumeCwd, AgentRightClickPaste, AgentScrollbackMouse, AgentStatusLineOverflow,
    AgentStatusLinePlace, AgentTuiPreferences, AgentTuiPreferencesPatch, AgentTuiPreset,
    AgentTuiRendering, AgentWelcomeTheme, MAX_PRESET_INPUT_BYTES, STATUS_LINE_ROWS,
    STATUS_LINE_SCOPES,
};

/// The keys it changes, as the `[tui]` table of `config.toml`.
pub(crate) fn patch_document(patch: &AgentTuiPreferencesPatch) -> Map<String, Value> {
    let mut table = Map::new();
    if !patch.keymap.is_empty() {
        let contexts = patch.keymap.iter().map(|(context, actions)| {
            let actions = actions
                .iter()
                .map(|(action, keys)| (action.clone(), key_value(keys.as_deref())))
                .collect();
            (context.clone(), Value::Object(actions))
        });
        table.insert("keymap".into(), Value::Object(contexts.collect()));
    }
    if !patch.presets.is_empty() {
        let slots = patch.presets.iter().map(|(slot, preset)| {
            // A label left out is written as null, so the merge
            // removes the one the file had.
            let value = preset.as_ref().map_or(
                Value::Null,
                |preset| serde_json::json!({ "input": preset.input, "label": preset.label }),
            );
            (slot.clone(), value)
        });
        table.insert("presets".into(), Value::Object(slots.collect()));
    }
    Map::from_iter([("tui".to_string(), Value::Object(table))])
}

pub(crate) fn section() -> SettingsSection {
    let items = || SettingKind::TextList {
        maximum_items: None,
        maximum_item_chars: None,
    };
    // The palette's entries are `<item>:<color>`: the status line's own item
    // ids, and the colours the interface reads (its sixteen ANSI names and
    // `#rrggbb`, which the editor also accepts typed).
    let palette = || SettingKind::Palette {
        maximum_items: None,
        maximum_item_chars: None,
        items: STATUS_LINE_ITEMS
            .iter()
            .map(|id| SettingChoice::new(*id, *id))
            .collect(),
        colors: STATUS_LINE_COLORS
            .iter()
            .map(|color| SettingChoice::new(*color, *color))
            .chain(
                STATUS_LINE_SCOPES
                    .iter()
                    .map(|scope| SettingChoice::new(format!("@{scope}"), format!("@{scope}"))),
            )
            .collect(),
    };
    let at_launch = |spec: SettingSpec| SettingSpec {
        apply: SettingApply::NextLaunch,
        ..spec
    };
    let mut settings = vec![
            at_launch(described(
                SettingSpec::new(
                    "tui.fullscreenTranscript",
                    "Fullscreen",
                    SettingKind::Boolean,
                ),
                "The interface draws the conversation itself; off, it goes into the terminal's scrollback",
            )),
            at_launch(described(
                SettingSpec::new(
                    "tui.alternateScreen",
                    "Alternate screen",
                    choice(&[("auto", "Automatic"), ("always", "Always"), ("never", "Never")]),
                ),
                "Whether the interface may use the alternate screen; automatic does, except in Terminal.app over SSH",
            )),
            described(
                SettingSpec::new(
                    "tui.scrollbackMouse",
                    "Scrollback mouse",
                    choice(&[("tail", "While the tail has a control"), ("off", "Off")]),
                ),
                "Whether Scrollback captures the mouse while its tail shows a control",
            ),
            described(
                SettingSpec::new(
                    "tui.agentsGrouping",
                    "Command center grouping",
                    choice(&[
                        ("project", "Project"),
                        ("directory", "Directory"),
                        ("status", "Status"),
                        ("model", "Model"),
                    ]),
                ),
                "How the command center (/agents) groups its sessions; g there changes it",
            ),
            described(
                SettingSpec::new(
                    "tui.resumeCwd",
                    "Resume directory",
                    choice(&[
                        ("current", "Where launched"),
                        ("session", "Where the session worked"),
                    ]),
                ),
                "The directory a resumed session works in; unset, asked when the two differ",
            ),
            described(SettingSpec::new("tui.groupToolCalls","Group tool calls",SettingKind::Boolean),"Summarize consecutive reads, searches and commands in one row"),
            described(SettingSpec::new("tui.collapseTurnDetails","Collapse tools at final answer",SettingKind::Boolean),"Fold tools, intermediate messages and thinking when the final answer is ready"),
            described(
                SettingSpec::new("tui.rawOutput", "Raw output", SettingKind::Boolean),
                "The conversation shown as the plain text it was made from",
            ),
            described(
                SettingSpec::new(
                    "tui.theme",
                    "Syntax theme",
                    SettingKind::Text {
                        maximum_chars: None,
                        secret: false,
                        nullable: true,
                    },
                ),
                "The syntax highlighting theme; unset, the default",
            ),
    ];
    settings.extend(input_settings());
    settings.extend([
            described(
                SettingSpec::new("tui.welcomeEnabled", "Welcome mascot", SettingKind::Boolean),
                "Show Hana in empty new conversations",
            ),
            described(
                SettingSpec::new("tui.welcomeTheme", "Welcome mascot theme", choice(&[
                    ("random", "Random"),
                    ("center", "Center: resting"),
                    ("left_peek", "Left edge: peeking"),
                    ("right_sleep", "Right: sleeping"),
                    ("right_read", "Right: reading"),
                    ("lower_left", "Lower left: half-hidden head"),
                ])),
                "Choose a fixed pose or a random pose for each new conversation",
            ),
            described(
                SettingSpec::new("tui.statusLine", "Status line", items()),
                "The status line's items, in order",
            ),
            described(
                SettingSpec::new(
                    "tui.statusLineOverflow",
                    "Status line overflow",
                    choice(&[
                        ("wrap-all", "Wrap both sides"),
                        ("wrap-left", "Keep the right side, wrap the left"),
                        ("truncate", "Cut the left side"),
                    ]),
                ),
                "What the footer does when a row does not fit beside the counts",
            ),
            described(
                SettingSpec::new(
                    "tui.statusLineColors",
                    "Status line colors",
                    SettingKind::Boolean,
                ),
                "Whether the status line's items take the theme's colors",
            ),
            described(
                SettingSpec::new(
                    "tui.statusLinePalette",
                    "Status line palette",
                    palette(),
                ),
                "Per-item colors for the status line, each `id:color`: one of the sixteen ANSI names, #rrggbb, or a theme scope as @entity.name.type that follows the theme; an item without one keeps the theme's",
            ),
            described(
                SettingSpec::new("tui.terminalTitle", "Terminal title", items()),
                "The terminal title's items, in order; none leaves the title alone",
            ),
            described(
                SettingSpec::new("tui.rendering.tables", "Tables", SettingKind::Boolean),
                "Pipe tables laid out in columns; off, shown as written",
            ),
            described(
                SettingSpec::new("tui.rendering.lists", "List markers", SettingKind::Boolean),
                "• bullets and ☐/☑ task boxes; off, - and [ ]/[x] as written",
            ),
            described(
                SettingSpec::new("tui.rendering.math", "Math", SettingKind::Boolean),
                "TeX formulas in Unicode notation; off, shown as written",
            ),
            described(
                SettingSpec::new(
                    "tui.rendering.mermaid",
                    "Mermaid diagrams",
                    SettingKind::Boolean,
                ),
                "```mermaid fences drawn as text diagrams; off, shown as code",
            ),
            at_launch(described(
                SettingSpec::new(
                    "tui.checkForUpdates",
                    "Check for updates",
                    SettingKind::Boolean,
                ),
                "At launch, asks GitHub at most once a day whether a newer release exists",
            )),
            described(
                SettingSpec::new("tui.commandAliases", "Extension command aliases", items()),
                "Short names for slash commands, written as short=owner:command",
            ),
            described(SettingSpec::new("tui.hiddenComponents","Hidden extension components",items()),"Owner-qualified extension IDs to hide from menus and command completion"),
    ]);
    SettingsSection::new(
        TUI,
        "Terminal interface",
        SettingsGroup::Interface,
        10,
        settings,
    )
}

fn input_settings() -> [SettingSpec; 8] {
    [
            described(
                SettingSpec::new("tui.composerStars", "Composer stars", SettingKind::Boolean),
                "Animate stars while the input box is empty",
            ),
            described(
                SettingSpec::new("tui.vimModeDefault", "Vim editing by default", SettingKind::Boolean),
                "Start in Vim Insert mode. /vim toggles editing for this TUI.",
            ),
            described(
                SettingSpec::new("tui.disablePasteBurst", "Disable paste burst detection", SettingKind::Boolean),
                "Treat rapid key sequences as typing. Bracketed pastes still work.",
            ),
            described(
                SettingSpec::new("tui.mouseScrollSpeed", "Transcript scroll speed", SettingKind::Number {
                    minimum: Some(f64::from_bits(1)),
                    maximum: None,
                }),
                "Rows per wheel event in the transcript. Positive fractions slow scrolling.",
            ),
            described(
                SettingSpec::new("tui.copyOnSelectClearSelection", "Clear after automatic copy", SettingKind::Boolean),
                "Clear read-only selections after a confirmed automatic copy. Drafts stay selected.",
            ),
            described(
                SettingSpec::new("tui.copyOnSelect", "Copy on selection", choice(&[
                    ("auto", "Automatic"),
                    ("always", "Always"),
                    ("never", "Never"),
                ])),
                "Automatically copy mouse selections when the terminal takes the copy shortcut, always, or never.",
            ),
            described(
                SettingSpec::new("tui.rightClickPaste", "Right-click paste", choice(&[
                    ("auto", "Automatic"),
                    ("on", "On"),
                    ("off", "Off"),
                ])),
                "Paste in fullscreen when the terminal delegates right clicks to the application.",
            ),
            described(
                SettingSpec::new("tui.questionEscBack", "Esc returns from optional questions", SettingKind::Boolean),
                "Keep answers and return to the prompt on Esc. When off, the interrupt shortcut also applies in optional questions.",
            ),
    ]
}

fn choice(values: &[(&str, &str)]) -> SettingKind {
    SettingKind::Choice {
        values: values
            .iter()
            .map(|(value, label)| SettingChoice::new(*value, *label))
            .collect(),
    }
}

/// The `[tui]` table, each setting read by its spec and each keymap entry
/// and preset on its own, a missing or invalid one taking its value in
/// `defaults`.
pub(crate) fn read_tui(
    read: &mut SettingsRead<'_>,
    defaults: &AgentTuiPreferences,
) -> AgentTuiPreferences {
    let mut tui = read.read(TUI, defaults, no_rule);
    let fields = read.fields();
    let Some(table) = fields.raw(TUI).and_then(Value::as_object) else {
        return tui;
    };
    let path = fields.path(TUI);
    let mut fields = Fields::nested(table, path, fields.repairs());
    read_entries(
        &mut fields,
        "keymap",
        &mut tui.keymap,
        |fields, context, keymap| {
            let below = keymap.entry(context.to_string()).or_default();
            read_entries(
                fields,
                context,
                below,
                |fields, action, actions| match fields.read_quiet::<KeySpec>(action, Ok) {
                    FieldRead::Valid(keys) => {
                        actions.insert(action.to_string(), keys.into_list());
                    }
                    FieldRead::Invalid => {
                        fields.invalid(action, Some("not a key or a list of keys; it is ignored"))
                    }
                    FieldRead::Missing => {}
                },
            );
            keymap.retain(|_, actions| !actions.is_empty());
        },
    );
    read_entries(
        &mut fields,
        "presets",
        &mut tui.presets,
        |fields, slot, presets| {
            let preset = fields
                .read_quiet::<AgentTuiPreset>(slot, |preset| preset.validate().map(|()| preset));
            match preset {
                FieldRead::Valid(preset) if AgentTuiPreset::is_slot(slot) => {
                    presets.insert(slot.to_string(), preset);
                }
                FieldRead::Missing => {}
                _ => fields.invalid(
                    slot,
                    Some("not a preset (a slot 0 to 9 with a valid input); it is ignored"),
                ),
            }
        },
    );
    tui
}

/// One key or a list of them, as `keymap` entries take either.
#[derive(Deserialize)]
#[serde(untagged)]
enum KeySpec {
    One(String),
    Many(Vec<String>),
}

impl KeySpec {
    fn into_list(self) -> Vec<String> {
        match self {
            Self::One(key) => vec![key],
            Self::Many(keys) => keys,
        }
    }
}

/// The keys of an entry as the file holds them: one key as a string, the
/// others as a list, `None` as null (removed).
fn key_value(keys: Option<&[String]>) -> Value {
    match keys {
        None => Value::Null,
        Some([key]) => Value::String(key.clone()),
        Some(keys) => serde_json::json!(keys),
    }
}

/// Reads each entry of the table at `field` with `decode`, over `target`
/// (what the layer below holds); a field that is not a table is left out.
fn read_entries<T>(
    fields: &mut Fields<'_>,
    field: &str,
    target: &mut T,
    mut decode: impl FnMut(&mut Fields<'_>, &str, &mut T),
) {
    let Some(raw) = fields.raw(field) else {
        return;
    };
    let Some(object) = raw.as_object() else {
        fields.invalid(field, Some("not a table; it is ignored"));
        return;
    };
    let path = fields.path(field);
    let mut nested = Fields::nested(object, path, fields.repairs());
    for key in object.keys() {
        decode(&mut nested, key, target);
    }
}

#[cfg(test)]
mod tests;
