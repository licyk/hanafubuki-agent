// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/keymap [debug]` (Codex's `keymap_setup.rs` and `keymap_setup/`): the
//! settings center at the keymap's page, where you pick an action, then replace its keys, add one, remove one, unbind it or put
//! its defaults back; a new key or chord is captured as it is pressed. A
//! change that would conflict with another action's keys, or with a key
//! the interface keeps, is refused with the reason; the others are saved
//! into `tui.keymap.<context>.<action>` and apply at once. `/keymap debug`
//! lists every action's keys as they resolved.

mod capture;
mod view;

use std::collections::BTreeMap;

use hanafubuki_agent_settings_types::AgentTuiPreferencesPatch;
use ratatui::style::Stylize;
use ratatui::text::Line;

use super::{CommandContext, CommandSpec};
use crate::app_event::{AppCommand, AppEvent, AppEventSender};
use crate::history_cell::{self, PlainHistoryCell};
use crate::keymap::{self, conflicts, Action, Binding, ACTIONS};
use crate::settings_center::{Attach, PageOverride};
use hanafubuki_agent_settings_types::SettingsGroup;

pub(super) static KEYMAP: CommandSpec = CommandSpec {
    name: "keymap",
    aliases: &[],
    description: "change the keys of the interface's actions",
    inline_args: true,
    during_task: true,
    needs_session: false,
    dispatch,
};

/// The settings center's page of `/keymap`.
pub(crate) static PAGE: PageOverride = PageOverride {
    id: "keymap",
    attach: Attach::Row {
        group: SettingsGroup::Interface,
        label: "Keymap",
        summary: "The keys of the interface's actions",
    },
    command: &KEYMAP,
    open: |context, _| open_picker(context),
};

fn dispatch(context: &mut CommandContext<'_>, args: &str) {
    match args.trim() {
        "" => super::open_settings(context, PAGE.id),
        "debug" => context.show_result(PlainHistoryCell::new(debug_lines())),
        _ => context.show_result(history_cell::new_error_event(
            "Usage: /keymap [debug]".to_string(),
        )),
    }
}

/// Every action, to pick one: the page's own stage of [`view::KeymapView`].
fn open_picker(context: &mut CommandContext<'_>) {
    let view = view::KeymapView::open(context.app_event_tx(), context.preferences().keymap.clone());
    context.show_view(Box::new(view));
}

fn save_extension(tx: &AppEventSender, name: &str, keys: Option<Vec<String>>) {
    let patch = AgentTuiPreferencesPatch {
        keymap: BTreeMap::from([(
            "composer".into(),
            BTreeMap::from([(name.to_string(), keys)]),
        )]),
        ..Default::default()
    };
    tx.send(AppEvent::Command(AppCommand::SavePreferences(
        patch,
        format!("Updated the shortcut for {name}."),
    )));
}

/// Saves `bindings` (`None`: the defaults) as `action`'s keys, unless they
/// conflict with another action's or a key the interface keeps.
pub(super) fn save(
    tx: &AppEventSender,
    action: Action,
    bindings: Option<Vec<Binding>>,
) -> Result<(), String> {
    let keymap = keymap::current();
    let resulting = bindings
        .clone()
        .unwrap_or_else(|| keymap::default_bindings(action));
    let candidate = keymap.with(action, resulting.clone());
    if let Some(conflict) = conflicts(&candidate)
        .into_iter()
        .find(|conflict| conflict.first == Some(action) || conflict.second == Some(action))
    {
        return Err(format!("{}; nothing was changed", conflict.message));
    }
    let spec = action.spec();
    let keys = bindings.map(|bindings| bindings.iter().map(Binding::spec).collect());
    let patch = AgentTuiPreferencesPatch {
        keymap: BTreeMap::from([(
            spec.context.name().to_string(),
            BTreeMap::from([(spec.name.to_string(), keys)]),
        )]),
        ..AgentTuiPreferencesPatch::default()
    };
    let label = if resulting.is_empty() {
        "unbound".to_string()
    } else {
        resulting
            .iter()
            .map(Binding::spec)
            .collect::<Vec<_>>()
            .join(", ")
    };
    let message = format!("{}: {label}.", action.path());
    tx.send(AppEvent::Command(AppCommand::SavePreferences(
        patch, message,
    )));
    Ok(())
}

/// `/keymap debug`: every action's keys as they resolved, the configured
/// ones marked, and the keys the interface keeps.
fn debug_lines() -> Vec<Line<'static>> {
    let keymap = keymap::current();
    let mut lines = vec![Line::from("/keymap debug".magenta())];
    for spec in &ACTIONS {
        let origin = if keymap.is_configured(spec.action) {
            "configured"
        } else {
            "default"
        };
        lines.push(Line::from(vec![
            format!("  {:<34}", spec.action.path()).into(),
            keymap.label(spec.action).cyan(),
            format!("  ({origin})").dim(),
        ]));
    }
    for (name, key) in keymap.extension_bindings() {
        lines.push(Line::from(vec![
            format!("  composer.{name}  ").into(),
            key.cyan(),
            "  (configured)".dim(),
        ]));
    }
    lines.push(Line::from(
        "  Kept by the interface: ctrl-c (interrupt, clear, quit; close a pager), ctrl-d (quit \
         from an empty composer), esc in views and popups."
            .dim(),
    ));
    lines
}
