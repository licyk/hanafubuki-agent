// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The `/keymap` page in one view: the action list (the command's own
//! page), an action's menu and the key capture are stages of it. The
//! settings center names the stage in its breadcrumbs (`subpage`) and Esc
//! goes back one stage: capture → menu → list → leaving the page.

use std::collections::BTreeMap;

use super::capture::{Capture, Ended, KeymapCapture};
use super::{save, save_extension};
use crate::app_event::AppEventSender;
use crate::bottom_pane::{BottomPaneView, CancellationEvent, ListSelectionView};
use crate::bottom_pane::{SelectionItem, SelectionViewParams};
use crate::keymap::{self, Action, Binding, ACTIONS};
use crate::render::renderable::Renderable;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyEvent, KeyEventKind, MouseEvent};
use ratatui::layout::Rect;

/// What choosing a row of the visible list does.
enum Choice {
    /// Opens the action's keys and the ways to change them.
    Action(Action),
    /// Opens a composer action's keys.
    Extension(String),
    Capture {
        action: Action,
        capture: Capture,
        add: bool,
        /// The menu row's name: the capture stage's breadcrumb.
        label: String,
    },
    CaptureExtension {
        name: String,
        capture: Capture,
        label: String,
    },
    Save {
        action: Action,
        bindings: Option<Vec<Binding>>,
    },
    ClearExtension(String),
}

enum Stage {
    List {
        list: Box<ListSelectionView>,
        choices: Vec<Choice>,
        /// The stage's breadcrumb title; `None` on the command's own page.
        title: Option<String>,
    },
    Capture {
        view: Box<KeymapCapture>,
        title: String,
    },
}

impl Stage {
    fn title(&self) -> Option<&str> {
        match self {
            Self::List { title, .. } => title.as_deref(),
            Self::Capture { title, .. } => Some(title),
        }
    }
}

pub(super) struct KeymapView {
    stages: Vec<Stage>,
    tx: AppEventSender,
    /// `tui.keymap` as the preferences hold it, for the extension bindings'
    /// conflicts.
    config: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    complete: bool,
}

impl KeymapView {
    /// The picker over the actions, the command's own page.
    pub(super) fn open(
        tx: AppEventSender,
        config: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    ) -> Self {
        let (items, choices) = action_items();
        let list = list_view(
            SelectionViewParams {
                title: Some("Keymap".to_string()),
                subtitle: Some("Pick an action to change its keys.".to_string()),
                items,
                is_searchable: true,
                search_placeholder: Some("Type to search actions".to_string()),
                ..Default::default()
            },
            &tx,
        );
        Self {
            stages: vec![Stage::List {
                list: Box::new(list),
                choices,
                title: None,
            }],
            tx,
            config,
            complete: false,
        }
    }

    fn push_list(
        &mut self,
        params: SelectionViewParams,
        choices: Vec<Choice>,
        title: Option<String>,
    ) {
        let list = list_view(params, &self.tx);
        self.stages.push(Stage::List {
            list: Box::new(list),
            choices,
            title,
        });
    }

    fn open_action(&mut self, action: Action) {
        let (params, choices) = action_menu(action);
        let title = Some(action.path());
        self.push_list(params, choices, title);
    }

    fn open_extension(&mut self, name: String) {
        let (params, choices) = extension_menu(&name);
        let title = Some(format!("composer.{name}"));
        self.push_list(params, choices, title);
    }

    fn capture(&mut self, title: String, view: KeymapCapture) {
        self.stages.push(Stage::Capture {
            view: Box::new(view),
            title,
        });
    }

    /// Esc, Ctrl-C or a list that finished without a choice: back a stage,
    /// or out of the page from the list.
    fn back(&mut self) {
        self.stages.pop();
        if self.stages.is_empty() {
            self.complete = true;
        }
    }

    fn choose(&mut self, choice: Choice) {
        match choice {
            Choice::Action(action) => self.open_action(action),
            Choice::Extension(name) => self.open_extension(name),
            Choice::Capture {
                action,
                capture,
                add,
                label,
            } => {
                let view = KeymapCapture::new(action, capture, add, self.tx.clone());
                self.capture(label, view);
            }
            Choice::CaptureExtension {
                name,
                capture,
                label,
            } => {
                let view = self.extension_capture(&name, capture);
                self.capture(label, view);
            }
            Choice::Save { action, bindings } => {
                if let Err(error) = save(&self.tx, action, bindings) {
                    let cell = crate::history_cell::new_error_event(format!("/keymap: {error}"));
                    self.tx.send(crate::app_event::AppEvent::CommandReport(
                        "keymap",
                        Box::new(cell),
                    ));
                }
                self.complete = true;
            }
            Choice::ClearExtension(name) => {
                save_extension(&self.tx, &name, None);
                self.complete = true;
            }
        }
    }

    /// Captures a composer action's new key and saves it as
    /// `tui.keymap.composer.<name>` unless the keymap refuses it.
    fn extension_capture(&self, name: &str, capture: Capture) -> KeymapCapture {
        let config = self.config.clone();
        let current = config
            .get("composer")
            .and_then(|actions| actions.get(name))
            .map(|keys| keys.join(", "))
            .unwrap_or_else(|| "unbound".into());
        let sender = self.tx.clone();
        let name = name.to_string();
        KeymapCapture::with_callback(
            format!("composer.{name}"),
            current,
            capture,
            false,
            move |binding| {
                let keys = vec![binding.spec()];
                let mut candidate = config.clone();
                candidate
                    .entry("composer".into())
                    .or_default()
                    .insert(name.clone(), keys.clone());
                let (_, warnings) = crate::keymap::Keymap::resolve(&candidate);
                if let Some(error) = warnings
                    .into_iter()
                    .find(|s| s.starts_with(&format!("tui.keymap.composer.{name} (")))
                {
                    return Err(error);
                }
                save_extension(&sender, &name, Some(keys));
                Ok(())
            },
        )
    }
}

impl BottomPaneView for KeymapView {
    fn subpage(&self) -> Option<&str> {
        self.stages.last().and_then(Stage::title)
    }

    fn hover_targets(&self, out: &mut Vec<Rect>) {
        match self.stages.last() {
            Some(Stage::List { list, .. }) => list.hover_targets(out),
            Some(Stage::Capture { view, .. }) => view.hover_targets(out),
            None => {}
        }
    }

    fn pointer_event(&mut self, mouse: MouseEvent) -> Option<KeyEvent> {
        match self.stages.last_mut() {
            Some(Stage::List { list, .. }) => list.pointer_event(mouse),
            Some(Stage::Capture { view, .. }) => view.pointer_event(mouse),
            None => None,
        }
    }

    fn handle_key_event(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        match self.stages.last_mut() {
            Some(Stage::List { list, choices, .. }) => {
                list.handle_key_event(key);
                match list.take_last_selected_index() {
                    Some(index) => {
                        if let Some(choice) = index_choice(choices, index) {
                            self.choose(choice);
                        }
                    }
                    None if list.is_complete() => self.back(),
                    None => {}
                }
            }
            Some(Stage::Capture { view, .. }) => {
                view.handle_key_event(key);
                match view.take_ended() {
                    Some(Ended::Saved) => self.complete = true,
                    Some(Ended::Cancelled) => self.back(),
                    None => {}
                }
            }
            None => {}
        }
    }

    fn is_complete(&self) -> bool {
        self.complete
    }

    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.complete = true;
        CancellationEvent::Handled
    }

    fn captures_keys(&self) -> bool {
        matches!(self.stages.last(), Some(Stage::Capture { .. }))
    }
}

impl Renderable for KeymapView {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        match self.stages.last() {
            Some(Stage::List { list, .. }) => list.render(area, buf),
            Some(Stage::Capture { view, .. }) => view.render(area, buf),
            None => {}
        }
    }

    fn desired_height(&self, width: u16) -> u16 {
        match self.stages.last() {
            Some(Stage::List { list, .. }) => list.desired_height(width),
            Some(Stage::Capture { view, .. }) => view.desired_height(width),
            None => 0,
        }
    }
}

/// The choice at `index` of `choices`: an index past the built choices (a
/// disabled row or none) names none.
fn index_choice(choices: &[Choice], index: usize) -> Option<Choice> {
    match choices.get(index)? {
        Choice::Action(action) => Some(Choice::Action(*action)),
        Choice::Extension(name) => Some(Choice::Extension(name.clone())),
        Choice::Capture {
            action,
            capture,
            add,
            label,
        } => Some(Choice::Capture {
            action: *action,
            capture: *capture,
            add: *add,
            label: label.clone(),
        }),
        Choice::CaptureExtension {
            name,
            capture,
            label,
        } => Some(Choice::CaptureExtension {
            name: name.clone(),
            capture: *capture,
            label: label.clone(),
        }),
        Choice::Save { action, bindings } => Some(Choice::Save {
            action: *action,
            bindings: bindings.clone(),
        }),
        Choice::ClearExtension(name) => Some(Choice::ClearExtension(name.clone())),
    }
}

fn list_view(params: SelectionViewParams, tx: &AppEventSender) -> ListSelectionView {
    let mut params = params;
    params.plain_surface = true;
    ListSelectionView::new(params, tx.clone())
}

fn action_items() -> (Vec<SelectionItem>, Vec<Choice>) {
    let keymap = keymap::current();
    let mut items: Vec<SelectionItem> = ACTIONS
        .iter()
        .map(|spec| {
            let action = spec.action;
            let path = action.path();
            SelectionItem {
                name: path.clone(),
                description: Some(format!("{} — {}", keymap.label(action), spec.description)),
                search_value: Some(format!("{path} {}", spec.description)),
                ..Default::default()
            }
        })
        .collect();
    let mut choices: Vec<Choice> = ACTIONS
        .iter()
        .map(|spec| Choice::Action(spec.action))
        .collect();
    for command in crate::commands::choices()
        .iter()
        .filter(|c| !matches!(c.target, crate::commands::directory::Target::Builtin))
    {
        let name = command.name.clone();
        let bound = keymap_extension_label(&name);
        items.push(SelectionItem {
            name: format!("composer.{name}"),
            description: Some(format!("{bound} — {}", command.description)),
            ..Default::default()
        });
        choices.push(Choice::Extension(name));
    }
    (items, choices)
}

fn keymap_extension_label(name: &str) -> String {
    keymap::current()
        .extension_bindings()
        .find(|(bound, _)| *bound == name)
        .map(|(_, key)| key)
        .unwrap_or_else(|| "unbound".into())
}

fn action_menu(action: Action) -> (SelectionViewParams, Vec<Choice>) {
    let keymap = keymap::current();
    let bindings = keymap.bindings(action).to_vec();
    let mut items = Vec::new();
    let mut choices = Vec::new();
    let captures: &[(Capture, &str)] = if action == Action::Leader {
        &[(Capture::Key, "a key")]
    } else {
        &[
            (Capture::Key, "a key"),
            (Capture::Chord, "two keys (a chord)"),
            (Capture::Leader, "the leader and a key"),
        ]
    };
    for (add, verb) in [(false, "Replace with"), (true, "Add")] {
        for (capture, what) in captures {
            items.push(SelectionItem {
                name: format!("{verb} {what}"),
                ..Default::default()
            });
            let label = format!("{verb} {what}");
            choices.push(Choice::Capture {
                action,
                capture: *capture,
                add,
                label,
            });
        }
    }
    for binding in &bindings {
        let kept: Vec<Binding> = bindings.iter().copied().filter(|b| b != binding).collect();
        items.push(SelectionItem {
            name: format!("Remove `{}`", binding.spec()),
            ..Default::default()
        });
        choices.push(Choice::Save {
            action,
            bindings: Some(kept),
        });
    }
    if !bindings.is_empty() {
        items.push(SelectionItem {
            name: "Unbind it".to_string(),
            ..Default::default()
        });
        choices.push(Choice::Save {
            action,
            bindings: Some(Vec::new()),
        });
    }
    if keymap.is_configured(action) {
        items.push(SelectionItem {
            name: "Put its default keys back".to_string(),
            ..Default::default()
        });
        choices.push(Choice::Save {
            action,
            bindings: None,
        });
    }
    let spec = action.spec();
    let params = SelectionViewParams {
        title: Some(action.path()),
        subtitle: Some(format!(
            "{} — now: {}",
            spec.description,
            keymap.label(action)
        )),
        items,
        ..Default::default()
    };
    (params, choices)
}

fn extension_menu(name: &str) -> (SelectionViewParams, Vec<Choice>) {
    let mut items = Vec::new();
    let mut choices = Vec::new();
    for (capture, label) in [
        (Capture::Key, "Set a key"),
        (Capture::Chord, "Set a chord"),
        (Capture::Leader, "Set a leader chord"),
    ] {
        items.push(SelectionItem {
            name: label.into(),
            ..Default::default()
        });
        choices.push(Choice::CaptureExtension {
            name: name.to_string(),
            capture,
            label: label.into(),
        });
    }
    items.push(SelectionItem {
        name: "Clear binding".into(),
        ..Default::default()
    });
    choices.push(Choice::ClearExtension(name.to_string()));
    let params = SelectionViewParams {
        title: Some(format!("composer.{name}")),
        items,
        ..Default::default()
    };
    (params, choices)
}
