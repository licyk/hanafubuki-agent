// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Two keys in a row (Codex's `keymap/chords.rs`): the first key of a chord
//! read where the input is waits for the second, which completes the chord
//! (handed on as its token) or cancels it; either way the keys are not
//! handed on themselves. An ordinary chord's first key expires after a
//! second; the leader waits until the next key.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

use super::{Action, Context, KeyStroke, Keymap};

/// How long an ordinary chord's first key waits for the second.
pub(crate) const CHORD_TIMEOUT: Duration = Duration::from_secs(1);

/// The first key of a chord, while it waits.
#[derive(Debug, Default)]
pub(crate) struct ChordState {
    pending: Option<Pending>,
}

#[derive(Debug)]
struct Pending {
    first: KeyStroke,
    at: Instant,
    leader: bool,
    extensions: Vec<(KeyStroke, Arc<crate::commands::Choice>)>,
}

/// What became of a key.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ChordStep {
    /// No chord: the key goes where it goes.
    Pass,
    /// The first key of a chord: kept, waiting for the second.
    Wait,
    /// The chord's token, to hand on in place of the keys.
    Complete(KeyEvent),
    Extension(Arc<crate::commands::Choice>),
    /// The second key completed no chord; both are dropped.
    Cancelled,
}

#[derive(Clone, Copy)]
enum Scope {
    Normal,
    Question,
    Split,
}

impl ChordState {
    /// A management view borrows only the three global divider actions.
    pub(crate) fn feed_split(
        &mut self,
        keymap: &Keymap,
        event: &KeyEvent,
        contexts: &[Context],
        now: Instant,
    ) -> ChordStep {
        self.feed_scope(keymap, event, contexts, &[], now, Scope::Split)
    }

    /// Takes `event`, read where `contexts` are.
    pub(crate) fn feed(
        &mut self,
        keymap: &Keymap,
        event: &KeyEvent,
        contexts: &[Context],
        now: Instant,
    ) -> ChordStep {
        self.feed_scope(keymap, event, contexts, &[], now, Scope::Normal)
    }

    pub(crate) fn feed_editor(
        &mut self,
        keymap: &Keymap,
        event: &KeyEvent,
        contexts: &[Context],
        vim: &[Context],
        now: Instant,
    ) -> ChordStep {
        self.feed_scope(keymap, event, contexts, vim, now, Scope::Normal)
    }

    pub(crate) fn feed_question(
        &mut self,
        keymap: &Keymap,
        event: &KeyEvent,
        vim: &[Context],
        now: Instant,
    ) -> ChordStep {
        self.feed_scope(
            keymap,
            event,
            &[Context::Chat, Context::Composer, Context::Editor],
            vim,
            now,
            Scope::Question,
        )
    }

    fn feed_scope(
        &mut self,
        keymap: &Keymap,
        event: &KeyEvent,
        contexts: &[Context],
        vim: &[Context],
        now: Instant,
        scope: Scope,
    ) -> ChordStep {
        use super::resolve::Expanded;
        let chords = || {
            keymap
                .chords_in(vim)
                .chain(keymap.chords_in(contexts))
                .filter(|chord| match scope {
                    Scope::Normal => true,
                    Scope::Split => {
                        chord.action.spec().context != Context::Global
                            || matches!(
                                chord.action,
                                Action::MoveDividerLeft
                                    | Action::MoveDividerRight
                                    | Action::EqualizePaneWidths
                            )
                    }
                    Scope::Question => {
                        chord.action.spec().context.vim()
                            || chord.action.spec().context == Context::Editor
                            || matches!(
                                chord.action,
                                Action::EditQueuedMessage
                                    | Action::PromptStackBack
                                    | Action::SkipQuestion
                                    | Action::Submit
                                    | Action::Queue
                                    | Action::PasteImage
                                    | Action::Undo
                                    | Action::Redo
                                    | Action::InterruptTurn
                            )
                    }
                })
        };
        let composer = matches!(scope, Scope::Normal) && contexts.contains(&Context::Composer);
        if let Some(pending) = self.pending.take() {
            let expired = !pending.leader && now.duration_since(pending.at) > CHORD_TIMEOUT;
            if !expired {
                if event.kind != KeyEventKind::Press {
                    self.pending = Some(pending);
                    return ChordStep::Wait;
                }
                if event.code == KeyCode::Esc {
                    return ChordStep::Cancelled;
                }
                if composer {
                    if let Some((_, choice)) = pending
                        .extensions
                        .into_iter()
                        .find(|(second, _)| second.matches(event))
                    {
                        return if choice.is_current() {
                            ChordStep::Extension(choice)
                        } else {
                            ChordStep::Cancelled
                        };
                    }
                }
                return chords()
                    .find(|chord| chord.first == pending.first && chord.second.matches(event))
                    .map_or(ChordStep::Cancelled, |chord| {
                        ChordStep::Complete(chord.token())
                    });
            }
        }
        if event.kind != KeyEventKind::Press {
            return ChordStep::Pass;
        }
        let Some(first) = KeyStroke::of(event) else {
            return ChordStep::Pass;
        };
        let mut extensions = Vec::new();
        if composer {
            for (name, binding) in &keymap.extensions {
                match *binding {
                    Expanded::Key(key) if key == first => {
                        if let Some(choice) = crate::commands::directory::lookup(name) {
                            return ChordStep::Extension(choice);
                        }
                    }
                    Expanded::Chord(prefix, second) if prefix == first => {
                        if let Some(choice) = crate::commands::directory::lookup(name) {
                            extensions.push((second, choice));
                        }
                    }
                    _ => {}
                }
            }
        }
        if extensions.is_empty() && !chords().any(|chord| chord.first == first) {
            return ChordStep::Pass;
        }
        let leader = keymap
            .bindings(Action::Leader)
            .contains(&super::Binding::Key(first));
        self.pending = Some(Pending {
            first,
            at: now,
            leader,
            extensions,
        });
        ChordStep::Wait
    }

    /// The leader was pressed and waits for its second key.
    pub(crate) fn leader_pending(&self) -> Option<KeyStroke> {
        self.pending
            .as_ref()
            .filter(|pending| pending.leader)
            .map(|pending| pending.first)
    }

    #[cfg(test)]
    pub(crate) fn pending(&self) -> Option<KeyStroke> {
        self.pending.as_ref().map(|pending| pending.first)
    }

    pub(crate) fn clear(&mut self) {
        self.pending = None;
    }
}
