// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use ratatui::crossterm::event::KeyCode;
use ratatui::crossterm::event::KeyEvent;
use ratatui::crossterm::event::KeyEventKind;
use ratatui::crossterm::event::KeyModifiers;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

#[cfg(test)]
const ALT_PREFIX: &str = "⌥ + ";
#[cfg(all(not(test), target_os = "macos"))]
const ALT_PREFIX: &str = "⌥ + ";
#[cfg(all(not(test), not(target_os = "macos")))]
const ALT_PREFIX: &str = "alt + ";
const CTRL_PREFIX: &str = "ctrl + ";
const SHIFT_PREFIX: &str = "shift + ";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct KeyBinding {
    key: KeyCode,
    modifiers: KeyModifiers,
}

impl KeyBinding {
    pub(crate) const fn new(key: KeyCode, modifiers: KeyModifiers) -> Self {
        Self { key, modifiers }
    }

    pub(crate) fn parts(self) -> (KeyCode, KeyModifiers) {
        (self.key, self.modifiers)
    }

    pub(crate) fn event(self) -> KeyEvent {
        KeyEvent::new(self.key, self.modifiers)
    }

    pub fn is_press(&self, event: KeyEvent) -> bool {
        self.key == event.code
            && self.modifiers == event.modifiers
            && (event.kind == KeyEventKind::Press || event.kind == KeyEventKind::Repeat)
    }
}

pub(crate) const fn plain(key: KeyCode) -> KeyBinding {
    KeyBinding::new(key, KeyModifiers::NONE)
}

pub(crate) const fn shift(key: KeyCode) -> KeyBinding {
    KeyBinding::new(key, KeyModifiers::SHIFT)
}

pub(crate) const fn ctrl(key: KeyCode) -> KeyBinding {
    KeyBinding::new(key, KeyModifiers::CONTROL)
}

fn modifiers_to_string(modifiers: KeyModifiers) -> String {
    let mut result = String::new();
    if modifiers.contains(KeyModifiers::CONTROL) {
        result.push_str(CTRL_PREFIX);
    }
    if modifiers.contains(KeyModifiers::SHIFT) {
        result.push_str(SHIFT_PREFIX);
    }
    if modifiers.contains(KeyModifiers::ALT) {
        result.push_str(ALT_PREFIX);
    }
    result
}

impl From<KeyBinding> for Span<'static> {
    fn from(binding: KeyBinding) -> Self {
        (&binding).into()
    }
}
impl From<&KeyBinding> for Span<'static> {
    fn from(binding: &KeyBinding) -> Self {
        let KeyBinding { key, modifiers } = binding;
        let modifiers = modifiers_to_string(*modifiers);
        let key = match key {
            KeyCode::Enter => "enter".to_string(),
            KeyCode::Char(' ') => "space".to_string(),
            KeyCode::Up => "↑".to_string(),
            KeyCode::Down => "↓".to_string(),
            KeyCode::Left => "←".to_string(),
            KeyCode::Right => "→".to_string(),
            KeyCode::PageUp => "pgup".to_string(),
            KeyCode::PageDown => "pgdn".to_string(),
            // Shift+Tab, as the keymap keeps it.
            KeyCode::BackTab => "shift + tab".to_string(),
            _ => format!("{key}").to_ascii_lowercase(),
        };
        Span::styled(format!("{modifiers}{key}"), key_hint_style())
    }
}

/// A key in a hint: bold, and explicitly not dim, so it reads as the key
/// even where it sits in a dimmed line. Codex blends it from the queried
/// terminal colours; the terminal is not queried here, so the weight alone
/// sets it apart.
fn key_hint_style() -> Style {
    Style::default()
        .add_modifier(Modifier::BOLD)
        .remove_modifier(Modifier::DIM)
}

/// A key label as a hint shows it: `↑/↓`, `v/V`, `arrows/hjkl` are one
/// label, insistence and all, as Codex emphasises them.
pub(crate) fn key_label_spans(label: &str) -> Vec<Span<'static>> {
    vec![Span::styled(label.to_owned(), key_hint_style())]
}

/// One hint, `keys` doing `label`: the keys emphasised, the action dimmed.
/// Every surface that names a key writes it through this, so the same key
/// looks the same everywhere.
pub(crate) fn hint_spans(keys: &str, label: &str) -> Vec<Span<'static>> {
    let mut spans = key_label_spans(keys);
    spans.push(Span::styled(
        format!(" {label}"),
        Style::default().add_modifier(Modifier::DIM),
    ));
    spans
}

/// A hint line written as `keys action · keys action`: each part's keys are
/// emphasised and its action dimmed, and a part with no action after its
/// keys (`esc`) is keys alone. The separator and any leading count
/// (`1/21`) stay dim.
pub(crate) fn hint_line(text: &str) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, hint) in text.split(" · ").enumerate() {
        if index > 0 {
            spans.push(dimmed(" · "));
        }
        // A surface that writes its hints after a label leaves the separator
        // that precedes the first one (`Browsing · ←/→ prompt`).
        if hint.is_empty() {
            continue;
        }
        spans.extend(part_spans(hint));
    }
    Line::from(spans)
}

fn dimmed(text: &str) -> Span<'static> {
    Span::styled(
        text.to_owned(),
        Style::default().add_modifier(Modifier::DIM),
    )
}

/// [`hint_line`] in the rows `width` allows: hints are packed whole, never
/// split between a key and its action, and a row that cannot hold the next
/// hint ends there. A surface with a row to spare asks for this rather than
/// cutting its hint off at the right edge.
pub(crate) fn hint_lines(text: &str, width: u16) -> Vec<Line<'static>> {
    fit_controls(text, width, u16::MAX).lines
}

/// Only fixed menu shortcuts are described here. A remappable shortcut
/// carries its binding from the keymap, and prose and legends have no target.
pub(crate) fn fixed_control(
    part: &str,
) -> crate::footer_hint::Hint<crate::footer_hint::Keys<KeyCode>> {
    use crate::footer_hint::Hint;
    use KeyCode::*;
    let (keys, label) = part.split_once(' ').unwrap_or((part, ""));
    match keys {
        "esc" => Hint::keys([(keys, Esc)], label, 9),
        "enter" | "space/enter" | "space" if keys != "space" || label.starts_with("or enter ") => {
            Hint::keys([(keys, Enter)], label, 7)
        }
        "↑/↓" => Hint::keys([("↑", Up), ("↓", Down)], label, 1),
        "l/r" => Hint::keys([("l", Char('l')), ("r", Char('r'))], label, 1),
        "1/2" => Hint::keys([("1", Char('1')), ("2", Char('2'))], label, 1),
        "1-9" | "0-9" => {
            let start = if keys == "1-9" { '1' } else { '0' };
            Hint::keys(
                (start..='9').map(|digit| (digit.to_string(), Char(digit))),
                label,
                1,
            )
        }
        "t" | "n" | "s" | "e" | "d" | "p" | "o" | "c" | "y" => {
            Hint::keys([(keys, Char(keys.chars().next().unwrap()))], label, 1)
        }
        _ => Hint {
            line: hint_line(part),
            action: None,
            priority: u8::from(keys == "?") * 6,
        },
    }
}

pub(crate) fn fit_controls(
    text: &str,
    width: u16,
    height: u16,
) -> crate::footer_hint::Footer<KeyCode> {
    crate::footer_hint::Footer::fit_keys(
        text.split(" · ")
            .filter(|p| !p.is_empty())
            .map(fixed_control)
            .collect(),
        width,
        height,
    )
}

/// One ` · `-separated part of a written hint, as [`hint_line`] shows it.
fn part_spans(part: &str) -> Vec<Span<'static>> {
    let split = part
        .rsplit_once(" + ")
        .and_then(|(_, tail)| {
            let end = part.len() - tail.len() + tail.find(' ')?;
            Some((&part[..end], &part[end + 1..]))
        })
        .or_else(|| part.split_once(' '));
    match split {
        Some((keys, action)) if looks_like_keys(keys) => hint_spans(keys, action),
        None if looks_like_keys(part) => key_label_spans(part),
        _ => vec![dimmed(part)],
    }
}

/// Whether `part` can be a key label: short, and shaped like one. A written
/// hint names at most a chord (`ctrl + a`, `shift + tab`), a slash-joined run
/// of alternatives (`↑/↓`, `v/V`, `arrows/hjkl/w/b/e`), or one named key.
fn looks_like_keys(part: &str) -> bool {
    const NAMED: [&str; 12] = [
        "esc",
        "enter",
        "tab",
        "space",
        "backspace",
        "delete",
        "insert",
        "home",
        "end",
        "pgup",
        "pgdn",
        "shift + tab",
    ];
    if part.is_empty() || part.len() > 32 {
        return false;
    }
    let lowered = part.to_ascii_lowercase();
    if NAMED.contains(&lowered.as_str()) {
        return true;
    }
    if let Some((modifier, key)) = lowered.rsplit_once(" + ") {
        return matches!(modifier, "ctrl" | "alt" | "shift")
            && !key.is_empty()
            && !key.contains(' ');
    }
    lowered
        .split('/')
        .all(|key| !key.is_empty() && !key.contains(' ') && !key.contains('.'))
}

pub(crate) fn has_ctrl_or_alt(mods: KeyModifiers) -> bool {
    (mods.contains(KeyModifiers::CONTROL) || mods.contains(KeyModifiers::ALT)) && !is_altgr(mods)
}

#[cfg(test)]
mod tests;

#[cfg(windows)]
#[inline]
pub(crate) fn is_altgr(mods: KeyModifiers) -> bool {
    mods.contains(KeyModifiers::ALT) && mods.contains(KeyModifiers::CONTROL)
}

#[cfg(not(windows))]
#[inline]
pub(crate) fn is_altgr(_mods: KeyModifiers) -> bool {
    false
}

/// A key in one canonical form: an uppercase letter as Shift and the lower
/// case one, a C0 control character as Ctrl and its letter, Shift+Tab as
/// BackTab. Terminals differ in which of these forms they report.
pub(crate) fn normalize_key_parts(
    key: KeyCode,
    mut modifiers: KeyModifiers,
) -> (KeyCode, KeyModifiers) {
    if key == KeyCode::BackTab || (key == KeyCode::Tab && modifiers.contains(KeyModifiers::SHIFT)) {
        modifiers.remove(KeyModifiers::SHIFT);
        return (KeyCode::BackTab, modifiers);
    }
    let KeyCode::Char(ch) = key else {
        return (key, modifiers);
    };
    if modifiers.is_empty() {
        if let Some(ctrl_char) = c0_control_char_to_ctrl_char(ch) {
            return normalize_key_parts(KeyCode::Char(ctrl_char), KeyModifiers::CONTROL);
        }
    }
    if ch.is_ascii_uppercase() {
        modifiers.insert(KeyModifiers::SHIFT);
        return (KeyCode::Char(ch.to_ascii_lowercase()), modifiers);
    }
    (key, modifiers)
}

fn c0_control_char_to_ctrl_char(ch: char) -> Option<char> {
    let code = u32::from(ch);
    match code {
        0x00 => Some(' '),
        0x01..=0x1a => char::from_u32(code - 0x01 + u32::from('a')),
        0x1c..=0x1f => char::from_u32(code - 0x1c + u32::from('4')),
        _ => None,
    }
}
