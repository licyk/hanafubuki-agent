// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/statusline [items] [--colors|--no-colors]`: with no argument, the
//! settings center at the status line's page, the setup view, which saves
//! `tui.statusLine`, `tui.statusLineColors`, `tui.statusLineOverflow` and
//! `tui.statusLinePalette`; with arguments, the status line of this run only
//! (Codex's `chatwidget/status_surface_commands.rs`).

use super::{CommandContext, CommandSpec};
use crate::app_event::AppEvent;
use crate::appearance::editor::StatusLineEditor;
use crate::appearance::items::StatusLineItem;
use crate::appearance::{known_ids, AppearanceEvent};
use crate::history_cell;
use crate::settings_center::{Attach, PageOverride};

pub(super) static STATUSLINE: CommandSpec = CommandSpec {
    name: "statusline",
    aliases: &[],
    description: "configure the status line under the composer",
    inline_args: true,
    during_task: true,
    needs_session: false,
    dispatch,
};

/// The settings center's page of `/statusline`.
pub(crate) static PAGE: PageOverride = PageOverride {
    id: "statusline",
    attach: Attach::Setting("tui.statusLine"),
    command: &STATUSLINE,
    open,
};

fn dispatch(context: &mut CommandContext<'_>, args: &str) {
    let args = args.trim();
    if args.is_empty() {
        return super::open_settings(context, PAGE.id);
    }
    // `/statusline palette`: an item's colour, from the items and colours
    // offered, or typed in.
    if args == "palette" {
        let view = crate::appearance::palette::PaletteView::new(
            context.app_event_tx(),
            context.appearance().palette_entries().to_vec(),
        );
        return context.show_view(Box::new(view));
    }
    match parse(args) {
        Ok(event) => context.send(AppEvent::Appearance(event)),
        Err(message) => context.show_result(history_cell::new_error_event(message)),
    }
}

fn open(context: &mut CommandContext<'_>, _record: Option<&str>) {
    let view = StatusLineEditor::new(context.appearance(), context.app_event_tx());
    context.show_view(Box::new(view));
}

/// The items named, in order, and the colours switch, for this run.
pub(super) fn parse(args: &str) -> Result<AppearanceEvent, String> {
    let mut items = Vec::new();
    let mut colors = None;
    for token in args.split_whitespace() {
        match token {
            "--colors" => colors = Some(true),
            "--no-colors" => colors = Some(false),
            id => match crate::appearance::status_source(id) {
                Some(_) if !items.iter().any(|item| item == id) => items.push(id.to_string()),
                Some(_) => {}
                None => {
                    return Err(format!(
                        "Unknown status-line item '{id}'. The items are: {}. \
                         Usage: /statusline [items] [--colors|--no-colors]",
                        known_ids::<StatusLineItem>()
                    ))
                }
            },
        }
    }
    Ok(AppearanceEvent::StatusLine {
        items: (!items.is_empty()).then_some(items),
        colors,
        positions: None,
        overflow: None,
        palette: None,
        save: false,
    })
}
