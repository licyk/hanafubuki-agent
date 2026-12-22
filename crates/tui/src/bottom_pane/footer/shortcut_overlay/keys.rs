// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! The keys the shortcut guide names beside a composer action: the new
//! line key and the paste-image key, as the terminal and the keymap bind
//! them.

use super::*;

/// The key that inserts a new line: Shift+Enter where the terminal reports
/// it, else the first other key.
pub(super) fn newline_key(props: &FooterProps<'_>) -> Option<KeyBinding> {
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
pub(super) fn paste_image_key(props: &FooterProps<'_>) -> Option<KeyBinding> {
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
