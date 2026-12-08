// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/cd [path]` (the home directory without one): the working directory
//! moves, a relative path read against the current one, and the session
//! goes on there (Codex's `/cd`). The Agent refuses while a turn, a
//! compaction or a background terminal runs. The project configuration
//! stays the one read at start.

use std::path::PathBuf;

use super::{send_session_call, CommandContext, CommandSpec};
use crate::agent_bridge::SessionCall;
use crate::bottom_pane::{SelectionItem, SelectionViewParams};
use crate::history_cell;

pub(super) static CD: CommandSpec = CommandSpec {
    name: "cd",
    aliases: &[],
    description: "change the working directory",
    inline_args: true,
    during_task: false,
    needs_session: false,
    dispatch,
};

/// What `/cd` adds once the directory moved.
pub(super) const PROJECT_NOTE: &str = "The project configuration (its trust level and its \
     config.toml) stays the one read at start until you restart.";

fn dispatch(context: &mut CommandContext<'_>, args: &str) {
    if args.trim().is_empty() {
        // No path asks where, rather than answering with the home directory:
        // the picker starts at the directory the session works in, which the
        // Agent that runs it knows — a peer's path cannot be typed from here.
        context.session_call(SessionCall::ListDirectories(None));
        return;
    }
    match expand_home(args.trim()) {
        Some(path) => context.session_call(SessionCall::ChangeDirectory(path)),
        None => context.add_to_history(history_cell::new_error_event(
            "/cd: there is no home directory to change to".to_string(),
        )),
    }
}

/// The directories of a path, to pick where the session works next.
///
/// `..` goes up, each subdirectory goes into it, and the row that names the
/// directory itself changes to it — the same `SessionCall::ChangeDirectory`
/// a typed path uses, so what happens afterwards (the message in the
/// conversation, the project note) is the same.
pub(super) fn on_directories(
    context: &mut CommandContext<'_>,
    path: PathBuf,
    entries: Vec<PathBuf>,
    error: Option<String>,
    label: String,
) {
    if let Some(error) = error {
        context.add_to_history(history_cell::new_error_event(format!("/cd: {error}")));
        return;
    }
    let shown = path.display().to_string();
    let mut items = Vec::with_capacity(entries.len() + 2);
    items.push(SelectionItem {
        name: USE_THIS.to_string(),
        description: Some(format!("Move the session's workspace to {shown}")),
        actions: vec![Box::new({
            let path = path.clone();
            move |tx| send_session_call(tx, SessionCall::ChangeDirectory(path.clone()))
        })],
        dismiss_on_select: true,
        ..Default::default()
    });
    // At a filesystem root there is nothing above it.
    if let Some(parent) = path.parent() {
        let parent = parent.to_path_buf();
        items.push(SelectionItem {
            name: "..".to_string(),
            search_value: Some(parent.display().to_string()),
            description: Some("Go up one directory".to_string()),
            actions: vec![Box::new(move |tx| {
                send_session_call(tx, SessionCall::ListDirectories(Some(parent.clone())))
            })],
            dismiss_on_select: true,
            ..Default::default()
        });
    }
    for entry in entries {
        let name = entry.file_name().map_or_else(
            || entry.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        items.push(SelectionItem {
            search_value: Some(entry.display().to_string()),
            name,
            actions: vec![Box::new(move |tx| {
                send_session_call(tx, SessionCall::ListDirectories(Some(entry.clone())))
            })],
            dismiss_on_select: true,
            ..Default::default()
        });
    }
    context.show_selection_view(SelectionViewParams {
        title: Some(format!("Choose a directory — {shown}")),
        subtitle: Some(format!(
            "Directories of the Agent serving this session ({label})."
        )),
        items,
        is_searchable: true,
        search_placeholder: Some("Type to search directories".to_string()),
        ..Default::default()
    });
}

/// The row that moves the session into the directory being browsed.
const USE_THIS: &str = "Use this directory";

/// `path`, with `~` (or nothing) for the home directory; `None` when `~`
/// is asked for and there is no home directory.
pub(super) fn expand_home(path: &str) -> Option<PathBuf> {
    let rest = match path {
        "" | "~" => "",
        _ => match path
            .strip_prefix("~/")
            .or_else(|| path.strip_prefix("~\\").filter(|_| cfg!(windows)))
        {
            Some(rest) => rest,
            None => return Some(PathBuf::from(path)),
        },
    };
    let home = std::env::home_dir()?;
    Some(if rest.is_empty() {
        home
    } else {
        home.join(rest)
    })
}

pub(super) fn on_reply(context: &mut CommandContext<'_>, roots: Vec<PathBuf>) {
    let mut roots = roots.into_iter();
    if let Some(first) = roots.next() {
        context.add_to_history(history_cell::new_info_event(
            format!("Working directory changed to {}", first.display()),
            Some(PROJECT_NOTE.to_string()),
        ));
    }
    for root in roots {
        context.add_to_history(history_cell::new_info_event(
            format!("Also in the workspace: {}", root.display()),
            None,
        ));
    }
}
