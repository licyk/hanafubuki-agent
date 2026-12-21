use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The longest input a preset holds, in UTF-8 bytes (Codex's limit).
pub const MAX_PRESET_INPUT_BYTES: usize = 8_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentTuiPreferences {
    /// The interface owns the screen and draws the conversation itself
    /// (when the alternate screen is allowed); otherwise the conversation
    /// goes into the terminal's scrollback. Read at launch.
    pub fullscreen_transcript: bool,
    pub alternate_screen: AgentAlternateScreen,
    /// Whether Scrollback takes the mouse while its tail shows an entry
    /// with a control, so a click reaches it.
    pub scrollback_mouse: AgentScrollbackMouse,
    /// How the command center (`/agents`) groups its sessions; `g` there
    /// changes it.
    pub agents_grouping: AgentAgentsGrouping,
    /// The directory a resumed or forked session works in: the one the
    /// interface was launched in, or the one the session recorded. `None`
    /// asks whenever the two differ.
    pub resume_cwd: Option<AgentResumeCwd>,
    /// The conversation shown as the plain text it was made from.
    pub raw_output: bool,
    pub group_tool_calls: bool,
    pub collapse_turn_details: bool,
    /// The syntax highlighting theme: a bundled theme's name, or a custom
    /// `<name>.tmTheme` in the data directory's `themes/`; `None` for the
    /// default.
    pub theme: Option<String>,
    /// Animate sparse stars in an empty composer.
    pub composer_stars: bool,
    /// Start composers in Vim Insert mode. The local /vim toggle is transient.
    pub vim_mode_default: bool,
    pub question_esc_back: bool,
    pub right_click_paste: AgentRightClickPaste,
    pub copy_on_select: AgentCopyOnSelect,
    pub copy_on_select_clear_selection: bool,
    pub mouse_scroll_speed: AgentMouseScrollSpeed,
    pub disable_paste_burst: bool,
    pub hidden_components: Vec<String>,
    pub command_aliases: Vec<String>,
    /// Show the empty-conversation mascot.
    pub welcome_enabled: bool,
    /// Random chooses once per fresh conversation.
    pub welcome_theme: AgentWelcomeTheme,
    /// The items of the status line under the composer, in order; empty
    /// for none.
    pub status_line: Vec<String>,
    /// What the footer does when a row does not fit beside the counts.
    pub status_line_overflow: AgentStatusLineOverflow,
    /// Whether the status line's items take the theme's colors.
    pub status_line_colors: bool,
    /// `id:color` per status line item, overriding the theme's colour for
    /// it (`model:cyan`, `context-window:#ff8800`). An item without an
    /// entry keeps the theme's.
    pub status_line_palette: Vec<String>,
    /// The items of the terminal's title, in order; empty to leave the
    /// title alone.
    pub terminal_title: Vec<String>,
    /// How the conversation's Markdown is drawn.
    pub rendering: AgentTuiRendering,
    /// `keymap.<context>.<action>`: the keys of an action, as the
    /// interface writes them (`ctrl-t`, `ctrl-x [`, `leader p`); empty
    /// unbinds it. A layer's entry replaces the one below it.
    pub keymap: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    /// `presets."0"` to `presets."9"`: an input the interface runs as if it
    /// were typed, a message or a slash command.
    pub presets: BTreeMap<String, AgentTuiPreset>,
    /// Whether the interface's launch asks GitHub, at most once every 20
    /// hours, whether a newer release exists, and the session header says so. Read
    /// at launch by the standalone command line.
    pub check_for_updates: bool,
}

/// The empty-conversation mascot's pose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentWelcomeTheme {
    #[default]
    Random,
    Center,
    LeftPeek,
    RightSleep,
    RightRead,
    LowerLeft,
}

/// One preset's slot: what it runs, and the name the menu shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTuiPreset {
    pub input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl AgentTuiPreset {
    /// Codex's rules: some text, not a shell command, at most
    /// [`MAX_PRESET_INPUT_BYTES`].
    pub fn validate(&self) -> Result<(), String> {
        if self.input.trim().is_empty() {
            return Err("a preset's input cannot be empty".to_string());
        }
        if self.input.trim_start().starts_with('!') {
            return Err(
                "a preset holds a message or a slash command, not a shell command".to_string(),
            );
        }
        if self.input.len() > MAX_PRESET_INPUT_BYTES {
            return Err(format!(
                "a preset's input cannot exceed {MAX_PRESET_INPUT_BYTES} bytes"
            ));
        }
        Ok(())
    }

    /// Whether `slot` names a preset's slot, `0` to `9`.
    pub fn is_slot(slot: &str) -> bool {
        slot.len() == 1 && slot.as_bytes()[0].is_ascii_digit()
    }
}

impl Default for AgentTuiPreferences {
    fn default() -> Self {
        Self {
            fullscreen_transcript: true,
            alternate_screen: AgentAlternateScreen::Auto,
            scrollback_mouse: AgentScrollbackMouse::Tail,
            agents_grouping: AgentAgentsGrouping::Project,
            resume_cwd: None,
            raw_output: false,
            group_tool_calls: false,
            collapse_turn_details: true,
            theme: None,
            composer_stars: true,
            vim_mode_default: false,
            question_esc_back: true,
            right_click_paste: AgentRightClickPaste::Auto,
            copy_on_select: AgentCopyOnSelect::Auto,
            copy_on_select_clear_selection: false,
            mouse_scroll_speed: Default::default(),
            disable_paste_burst: false,
            hidden_components: Vec::new(),
            command_aliases: Vec::new(),
            welcome_enabled: true,
            welcome_theme: AgentWelcomeTheme::Random,
            status_line: DEFAULT_STATUS_LINE.map(String::from).to_vec(),
            status_line_overflow: AgentStatusLineOverflow::default(),
            status_line_colors: true,
            status_line_palette: Vec::new(),
            terminal_title: DEFAULT_TERMINAL_TITLE.map(String::from).to_vec(),
            rendering: AgentTuiRendering::default(),
            keymap: BTreeMap::new(),
            presets: BTreeMap::new(),
            check_for_updates: true,
        }
    }
}

/// `[tui.rendering]`: the Markdown constructs drawn as the terminal shows
/// them; one turned off is shown as the model wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentTuiRendering {
    /// Pipe tables laid out in columns (or as key/value records when too
    /// wide), tables in a ```` ```md ```` fence included.
    pub tables: bool,
    /// `•` bullets and `☐`/`☑` task-list boxes, for `-` and `[ ]`/`[x]`.
    pub lists: bool,
    /// TeX math between `$…$`, `\(…\)`, `$$…$$` and `\[…\]` in Unicode
    /// notation; off, each formula's source as written.
    pub math: bool,
    /// A ```` ```mermaid ```` fence drawn as a text diagram when its family
    /// and size allow; off, shown as code.
    pub mermaid: bool,
}

impl Default for AgentTuiRendering {
    fn default() -> Self {
        Self {
            tables: true,
            lists: true,
            math: true,
            mermaid: true,
        }
    }
}

/// What the footer does when a row does not fit beside the counts on its
/// right.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentStatusLineOverflow {
    /// The counts keep their row and the left side moves under them.
    WrapLeft,
    /// Both sides move: the left side wraps to the next row.
    #[default]
    WrapAll,
    /// The left side is cut where the counts begin.
    Truncate,
}

/// The rows the status line may take: the footer draws as many as its items
/// need, up to this.
pub const STATUS_LINE_ROWS: u8 = 9;

/// The theme scopes a `tui.statusLinePalette` entry may name after `@`, as
/// the status line's own accents do: they follow a change of theme where the
/// ANSI names do not.
pub const STATUS_LINE_SCOPES: &[&str] = &[
    "entity.name.type",
    "support.type",
    "variable",
    "string",
    "markup.underline.link",
    "entity.name.function",
    "entity.name.tag",
    "markup.inserted",
    "markup.deleted",
    "invalid",
    "constant.numeric",
    "constant",
    "comment",
    "constant.other",
    "markup.heading",
    "entity.name.section",
    "storage.modifier",
    "keyword.operator",
];

/// Where an item of the status line sits: `left-1` to `right-9`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AgentStatusLinePlace {
    /// The row, from 1.
    pub row: u8,
    /// The row's right edge rather than its left.
    pub right: bool,
}

impl Default for AgentStatusLinePlace {
    fn default() -> Self {
        Self {
            row: 1,
            right: false,
        }
    }
}

impl AgentStatusLinePlace {
    /// What `value` says, `left-1` to `right-9`; `None` for anything else.
    pub fn parse(value: &str) -> Option<Self> {
        let (side, row) = value.split_once('-')?;
        let row: u8 = row
            .parse()
            .ok()
            .filter(|row| (1..=STATUS_LINE_ROWS).contains(row))?;
        match side {
            "left" => Some(Self { row, right: false }),
            "right" => Some(Self { row, right: true }),
            _ => None,
        }
    }

    /// The value `parse` reads, `left-1` to `right-9`.
    pub fn value(self) -> String {
        format!("{}-{}", if self.right { "right" } else { "left" }, self.row)
    }
}

/// Codex's defaults, with the counts at the right of the second row, where
/// the footer used to keep them of its own.
const DEFAULT_STATUS_LINE: [&str; 6] = [
    "model-with-reasoning",
    "current-dir",
    "session-title",
    "terminals:right-2",
    "agents:right-2",
    "warnings:right-2",
];
const DEFAULT_TERMINAL_TITLE: [&str; 3] = ["activity", "session-title", "project-name"];

/// Whether the interface may use the terminal's alternate screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAlternateScreen {
    /// Yes, but not in Terminal.app over SSH.
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentCopyOnSelect {
    #[default]
    Auto,
    Always,
    Never,
}

/// Positive, finite transcript rows per mouse wheel event.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "f64")]
pub struct AgentMouseScrollSpeed(f64);

// Construction excludes NaN.
impl Eq for AgentMouseScrollSpeed {}

impl Default for AgentMouseScrollSpeed {
    fn default() -> Self {
        Self(1.0)
    }
}

impl TryFrom<f64> for AgentMouseScrollSpeed {
    type Error = &'static str;
    fn try_from(rows: f64) -> Result<Self, Self::Error> {
        if rows > 0.0 && rows.is_finite() {
            Ok(Self(rows))
        } else {
            Err("expected a finite positive scroll speed")
        }
    }
}

impl AgentMouseScrollSpeed {
    pub fn rows(self) -> f64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentRightClickPaste {
    #[default]
    Auto,
    On,
    Off,
}

/// When Scrollback takes the mouse, which also takes the wheel from the
/// terminal's own scrolling.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentScrollbackMouse {
    /// While the tail shows an entry with a control, until the first turn
    /// of the wheel; taken again at the next key or entry.
    #[default]
    Tail,
    /// Never: the keyboard and the transcript only.
    Off,
}

/// The headings the command center groups its sessions under (Codex's
/// `agents_overview_grouping`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAgentsGrouping {
    /// The repository a session ran in, its worktrees with it, and the
    /// directory within it; outside a repository, the directory.
    #[default]
    Project,
    Directory,
    Status,
    Model,
}

/// The directory a resumed session works in (Codex's `resume_cwd`): the one
/// the interface was launched in, or the one the session recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentResumeCwd {
    /// Where the interface was launched; the session's own tree is not
    /// entered.
    Current,
    /// Where the session worked, as its record names it.
    Session,
}

/// A change to `[tui]`'s keymap and presets, which have no spec: each
/// entry present is written, the others keep what the file holds. The
/// other `[tui]` keys are written by key (`AgentConfig::write_values`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AgentTuiPreferencesPatch {
    /// Keymap entries to write: `None` removes the entry (the default
    /// applies again), an empty list unbinds the action.
    pub keymap: BTreeMap<String, BTreeMap<String, Option<Vec<String>>>>,
    /// Presets to write: `None` empties the slot.
    pub presets: BTreeMap<String, Option<AgentTuiPreset>>,
}
