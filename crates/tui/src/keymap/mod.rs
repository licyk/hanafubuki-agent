// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The keymap (Codex's `keymap.rs` and `keymap/`): which keys trigger each
//! of the interface's actions ([`actions`], [`catalogue`]), resolved from `tui.keymap`
//! over the defaults ([`resolve`]), with chords and the leader key
//! ([`chords`]).
//!
//! The interface reads its keys on one thread, the app loop's, so the
//! keymap in force is that thread's ([`current`], [`install`]): every text
//! field, view and overlay asks it, and `/keymap` replaces it when it saves.
//! A test thread starts with the defaults.
//!
//! A chord completed is handed on as a key of its own, a function key past
//! the keyboard's (its token), which the action's keys include: the handlers
//! read a chord's action as they read a key's.

mod actions;
mod catalogue;
mod chords;
mod resolve;
mod spec;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

pub(crate) use actions::{Action, Context};
pub(crate) use catalogue::ACTIONS;
pub(crate) use chords::{ChordState, ChordStep};
pub(crate) use resolve::{conflicts, parse_keys};
pub(crate) use spec::{Binding, KeyStroke};

/// The first function key that stands for a completed chord.
const FIRST_TOKEN: u8 = 100;

/// The keys of every action.
#[derive(Debug)]
pub(crate) struct Keymap {
    /// Each action's bindings, by `Action as usize`.
    bindings: Vec<Vec<Binding>>,
    /// Whether the configuration set the action's bindings.
    configured: Vec<bool>,
    /// The keys each action matches: its keys, and its chords' tokens.
    strokes: Vec<Vec<KeyStroke>>,
    chords: Vec<Chord>,
    extensions: Vec<(String, resolve::Expanded)>,
}

/// A chord, with the action it triggers and its token.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Chord {
    pub(crate) first: KeyStroke,
    pub(crate) second: KeyStroke,
    pub(crate) action: Action,
    token: u8,
}

thread_local! {
    static CURRENT: RefCell<Rc<Keymap>> = RefCell::new(Rc::new(Keymap::default()));
}

/// The keymap in force on this thread.
pub(crate) fn current() -> Rc<Keymap> {
    CURRENT.with(|current| current.borrow().clone())
}

/// Makes `keymap` the one in force on this thread.
pub(crate) fn install(keymap: Keymap) {
    CURRENT.with(|current| *current.borrow_mut() = Rc::new(keymap));
}

/// The first key of `action` in the keymap in force, for a hint.
pub(crate) fn hint(action: Action) -> Option<crate::key_hint::KeyBinding> {
    CURRENT.with(|current| current.borrow().hint(action))
}

/// `action`'s keys when the configuration names none.
pub(crate) fn default_bindings(action: Action) -> Vec<Binding> {
    resolve::defaults().swap_remove(action as usize)
}

/// Whether `event` triggers `action` in the keymap in force.
pub(crate) fn matches(action: Action, event: &KeyEvent) -> bool {
    CURRENT.with(|current| current.borrow().matches(action, event))
}

// Windows reports AltGr as Ctrl+Alt. Like Codex, give just these two
// editor bindings priority over literal input, including in paste bursts.
const BEFORE_ALTGR: [Action; 2] = [Action::InsertNewline, Action::DeleteBackwardWord];

pub(crate) fn editor_char(event: &KeyEvent) -> Option<char> {
    let KeyCode::Char(ch) = event.code else {
        return None;
    };
    if ch.is_control()
        || crate::key_hint::has_ctrl_or_alt(event.modifiers)
        || (crate::key_hint::is_altgr(event.modifiers)
            && BEFORE_ALTGR
                .into_iter()
                .any(|action| matches(action, event)))
    {
        return None;
    }
    Some(ch)
}

/// Repeats may move or edit text, never submit a second time, dismiss
/// the next dialog, or interrupt the task that a key just started.
pub(crate) fn ignore_key(key: &KeyEvent) -> bool {
    match key.kind {
        KeyEventKind::Release => true,
        KeyEventKind::Press => false,
        KeyEventKind::Repeat => {
            matches!(
                key.code,
                KeyCode::Esc | KeyCode::Enter | KeyCode::Tab | KeyCode::BackTab
            ) || (key.modifiers == KeyModifiers::CONTROL
                && matches!(key.code, KeyCode::Char('c' | 'd')))
                || ACTIONS.iter().any(|s| {
                    !s.context.vim()
                        && !matches!(
                            s.context,
                            Context::Editor
                                | Context::Pager
                                | Context::Transcript
                                | Context::Agents
                        )
                        && !matches!(s.action, Action::HistoryPrevious | Action::HistoryNext)
                        && matches(s.action, key)
                })
        }
    }
}

impl Default for Keymap {
    fn default() -> Self {
        Self::resolve(&BTreeMap::new()).0
    }
}

impl Keymap {
    /// The keymap `config` (`tui.keymap`) asks for, and what of it was left
    /// out.
    pub(crate) fn resolve(
        config: &BTreeMap<String, BTreeMap<String, Vec<String>>>,
    ) -> (Self, Vec<String>) {
        let (bindings, configured, mut warnings) = resolve::resolve(config);
        let extensions = config
            .get("composer")
            .map(|saved| resolve::extension_keys(saved, &bindings, &mut warnings))
            .unwrap_or_default();
        let mut keymap = Self::from_bindings(bindings, configured);
        // Legacy terminals report Ctrl+/ as Ctrl+_ or Ctrl+7 and
        // Ctrl+] as Ctrl+5. An explicit key or chord takes precedence.
        for (action, normal, aliases) in [
            (Action::ToggleSideConversation, '/', &['_', '7'][..]),
            (Action::SkipQuestion, ']', &['5'][..]),
        ] {
            if keymap.is_configured(action)
                || !keymap
                    .bindings(action)
                    .iter()
                    .any(|b| matches!(b,Binding::Key(k) if k.code()==KeyCode::Char(normal)))
            {
                continue;
            }
            for &c in aliases {
                let Some(key) = KeyStroke::new(KeyCode::Char(c), KeyModifiers::CONTROL) else {
                    continue;
                };
                if !ACTIONS.iter().any(|s| actions::PATHS[0].contains(&s.context) && keymap.strokes[s.action as usize].contains(&key))
                    && !keymap.chords_in(actions::PATHS[0]).any(|chord| chord.first == key)
                    && !extensions.iter().any(|(_,binding)|matches!(binding, resolve::Expanded::Key(k) | resolve::Expanded::Chord(k,_) if *k==key)) {
                    keymap.strokes[action as usize].push(key);
                }
            }
        }
        keymap.extensions = extensions;
        (keymap, warnings)
    }

    fn from_bindings(bindings: Vec<Vec<Binding>>, configured: Vec<bool>) -> Self {
        let leaders: Vec<KeyStroke> = bindings[Action::Leader as usize]
            .iter()
            .filter_map(|binding| match binding {
                Binding::Key(key) => Some(*key),
                _ => None,
            })
            .collect();
        let mut chords = Vec::new();
        let mut strokes = Vec::with_capacity(bindings.len());
        for spec in &ACTIONS {
            let mut keys = Vec::new();
            for binding in &bindings[spec.action as usize] {
                let pairs = match *binding {
                    Binding::Key(key) => {
                        keys.push(key);
                        continue;
                    }
                    Binding::Chord(first, second) => vec![(first, second)],
                    Binding::Leader(second) => {
                        leaders.iter().map(|leader| (*leader, second)).collect()
                    }
                };
                for (first, second) in pairs {
                    let Some(token) = u8::try_from(chords.len())
                        .ok()
                        .and_then(|index| FIRST_TOKEN.checked_add(index))
                    else {
                        continue;
                    };
                    chords.push(Chord {
                        first,
                        second,
                        action: spec.action,
                        token,
                    });
                    keys.extend(KeyStroke::new(KeyCode::F(token), KeyModifiers::NONE));
                }
            }
            strokes.push(keys);
        }
        Self {
            bindings,
            configured,
            strokes,
            chords,
            extensions: Vec::new(),
        }
    }

    /// Whether `event` triggers `action`.
    pub(crate) fn matches(&self, action: Action, event: &KeyEvent) -> bool {
        if crate::key_hint::is_altgr(event.modifiers)
            && matches!(event.code, KeyCode::Char(_))
            && BEFORE_ALTGR.contains(&action)
        {
            return event.kind != KeyEventKind::Release
                && KeyStroke::new(event.code, event.modifiers)
                    .is_some_and(|key| self.strokes[action as usize].contains(&key));
        }
        self.strokes[action as usize]
            .iter()
            .any(|key| key.matches(event))
    }

    /// A click uses the same dispatch stroke as the key or completed chord.
    pub(crate) fn primary_stroke(&self, action: Action) -> Option<crate::key_hint::KeyBinding> {
        self.strokes[action as usize].first().map(KeyStroke::hint)
    }

    pub(crate) fn bindings(&self, action: Action) -> &[Binding] {
        &self.bindings[action as usize]
    }

    pub(crate) fn extension_bindings(&self) -> impl Iterator<Item = (&str, String)> {
        self.extensions
            .iter()
            .map(|(name, key)| (name.as_str(), resolve::spec(key)))
    }

    /// Help opens on an empty draft. Queue has no input to submit, but
    /// chord prefixes (including extensions) must retain their meaning.
    pub(crate) fn available_in_guide(&self, code: KeyCode, vim: bool) -> bool {
        let event = KeyEvent::new(code, KeyModifiers::NONE);
        !ACTIONS.iter().any(|spec| {
            spec.context != Context::Agents
                && (vim || !spec.context.vim())
                && spec.action != Action::Queue
                && self.matches(spec.action, &event)
        }) && !self.chords.iter().any(|chord| {
            chord.action.spec().context != Context::Agents
                && (vim || !chord.action.spec().context.vim())
                && chord.first.matches(&event)
        }) && !self.extensions.iter().any(|(_, binding)| match binding {
            resolve::Expanded::Key(key) | resolve::Expanded::Chord(key, _) => key.matches(&event),
        })
    }

    pub(crate) fn is_configured(&self, action: Action) -> bool {
        self.configured[action as usize]
    }

    /// The first usable binding for a hint, expanding a leader chord to its keys.
    pub(crate) fn primary_label(&self, action: Action) -> Option<String> {
        self.bindings(action)
            .iter()
            .find_map(|binding| match binding {
                Binding::Leader(second) => {
                    let leader = self.bindings(Action::Leader).first()?;
                    Some(format!("{} {}", leader.spec(), second.spec()))
                }
                binding => Some(binding.spec()),
            })
    }

    /// The first key of `action` to show in a hint; `None` when it has
    /// only chords or nothing.
    pub(crate) fn hint(&self, action: Action) -> Option<crate::key_hint::KeyBinding> {
        self.bindings(action)
            .iter()
            .find_map(|binding| match binding {
                Binding::Key(key) => Some(key.hint()),
                _ => None,
            })
    }

    /// `action`'s keys as `tui.keymap` writes them (`ctrl-t, f3`), or
    /// `unbound`.
    pub(crate) fn label(&self, action: Action) -> String {
        let keys: Vec<String> = self.bindings(action).iter().map(Binding::spec).collect();
        if keys.is_empty() {
            "unbound".to_string()
        } else {
            keys.join(", ")
        }
    }

    /// The chords read in `contexts`.
    pub(crate) fn chords_in<'a>(
        &'a self,
        contexts: &'a [Context],
    ) -> impl Iterator<Item = &'a Chord> + 'a {
        self.chords
            .iter()
            .filter(|chord| contexts.contains(&chord.action.spec().context))
    }

    /// The bindings with `action`'s replaced by `bindings`: the keymap
    /// `/keymap` would save, and the conflicts it would have.
    pub(crate) fn with(&self, action: Action, bindings: Vec<Binding>) -> Vec<Vec<Binding>> {
        let mut all = self.bindings.clone();
        all[action as usize] = bindings;
        let mut configured = self.configured.clone();
        configured[action as usize] = true;
        resolve::give_way(&mut all, &configured, &[]);
        all
    }
}

impl Chord {
    /// The key that stands for this chord, handed on once it is completed.
    pub(crate) fn token(&self) -> KeyEvent {
        KeyEvent::new(KeyCode::F(self.token), KeyModifiers::NONE)
    }
}

#[cfg(test)]
mod tests;
