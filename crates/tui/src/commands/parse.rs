// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What a submitted text is (Codex's `slash_dispatch.rs` split): a command
//! with the text after its name when it takes any, a `/name` that names
//! none, or a message. The composer reads what is typed with it, and so is
//! what a preset or `/config` runs.

use super::{choices, Choice};
use std::sync::Arc;

pub(crate) enum ParsedInput<'a> {
    /// The command, with its arguments (empty when it takes none).
    Command(Arc<Choice>, String),
    /// `/name` naming no command: not sent.
    Unrecognized(&'a str),
    /// A message, as it is: text that is no command, text after a command
    /// that takes none, a leading space, a path with a slash in its name.
    Message,
}

pub(crate) fn parse_input(text: &str) -> ParsedInput<'_> {
    let Some((name, rest)) = slash_name(text) else {
        return ParsedInput::Message;
    };
    match choices()
        .iter()
        .find(|cmd| cmd.names().any(|n| n == name))
        .cloned()
    {
        Some(command) if command.inline_args => {
            ParsedInput::Command(command, rest.trim_end().to_string())
        }
        Some(command) if rest.is_empty() => ParsedInput::Command(command, String::new()),
        Some(_) => ParsedInput::Message,
        None if name.contains('/') => ParsedInput::Message,
        None => ParsedInput::Unrecognized(name),
    }
}

/// The `/name` a line starts with and what follows it, trimmed at the start.
fn slash_name(line: &str) -> Option<(&str, &str)> {
    let stripped = line.strip_prefix('/')?;
    let name_end = stripped
        .char_indices()
        .find(|(_, ch)| ch.is_whitespace())
        .map_or(stripped.len(), |(idx, _)| idx);
    let name = &stripped[..name_end];
    if name.is_empty() {
        return None;
    }
    Some((name, stripped[name_end..].trim_start()))
}

impl Choice {
    pub(crate) fn first_argument_choices(&self) -> &'static [&'static str] {
        if !matches!(self.target, super::directory::Target::Builtin) {
            return &[];
        }
        match self.name.as_str() {
            "raw" => &["on", "off"],
            "goal" => &["clear", "edit", "pause", "resume", "--tokens"],
            "mcp" => &["verbose", "login"],
            "keymap" => &["debug"],
            "review" => &["cancel"],
            _ => &[],
        }
    }

    /// The choices the first argument of this command takes: the static
    /// ones above, and for `/remote` what this connection can switch to —
    /// `local`, then every named server in the configuration.
    pub(crate) fn argument_choices(&self, remote_servers: &[String]) -> Vec<String> {
        if self.name == "remote" && matches!(self.target, super::directory::Target::Builtin) {
            return std::iter::once("local".to_string())
                .chain(remote_servers.iter().cloned())
                .collect();
        }
        self.first_argument_choices()
            .iter()
            .map(|value| (*value).to_string())
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Argument {
    pub(crate) command: Arc<Choice>,
    pub(crate) range: std::ops::Range<usize>,
    pub(crate) word: String,
    /// The choices this argument can take, as the connection stands now.
    pub(crate) choices: Vec<String>,
}

pub(crate) fn argument_at(
    text: &str,
    cursor: usize,
    remote_servers: &[String],
) -> Option<Argument> {
    let (name, args) = slash_name(text)?;
    let start = text.len() - args.len();
    let end = start + args.find(char::is_whitespace).unwrap_or(args.len());
    if start == 1 + name.len() || !(start..=end).contains(&cursor) || text[..start].contains('\n') {
        return None;
    }
    let command = choices()
        .iter()
        .find(|c| c.names().any(|n| n == name))
        .cloned()?;
    let word = &text[start..end];
    let choices = command.argument_choices(remote_servers);
    if choices.iter().any(|value| value == word)
        || !choices.iter().any(|value| value.starts_with(word))
    {
        return None;
    }
    Some(Argument {
        command,
        range: start..end,
        word: word.into(),
        choices,
    })
}
