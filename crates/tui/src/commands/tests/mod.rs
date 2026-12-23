mod extensions;
use super::*;

#[test]
fn every_command_is_found_by_its_name_and_its_aliases() {
    for &(command, _) in BUILTINS {
        for name in command.names() {
            assert_eq!(find(name), Some(command), "/{name}");
        }
    }
    assert_eq!(find("quit"), Some(&exit::EXIT));
    assert_eq!(find("clean"), Some(&terminals::STOP));
    assert_eq!(find("cwd"), Some(&pwd::PWD));
    assert_eq!(find("cd"), Some(&cd::CD));
    assert_eq!(find("mod"), None);
    assert_eq!(find("subagents"), Some(&subagents::SUBAGENTS));
    assert_eq!(find("subagent"), None);
}

#[test]
fn names_are_unique_across_commands() {
    let mut names: Vec<&str> = BUILTINS
        .iter()
        .map(|(c, _)| *c)
        .flat_map(CommandSpec::names)
        .collect();
    let all = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all, "{names:?}");
}

#[test]
fn the_table_keeps_the_presentation_order() {
    let names: Vec<&str> = BUILTINS
        .iter()
        .map(|(c, _)| *c)
        .map(|command| command.name)
        .collect();
    assert_eq!(
        names,
        [
            "advisor",
            "advisor-off",
            "advisor-manual",
            "advisor-settings",
            "advisor-stats",
            "model",
            "effort",
            "providers",
            "mode",
            "plan",
            "role",
            "permissions",
            "approve",
            "setup-default-sandbox",
            "skills",
            "rename",
            "new",
            "archive",
            "delete",
            "resume",
            "fork",
            "worktree",
            "init",
            "compact",
            "compression",
            "control",
            "recap",
            "review",
            "side",
            "sidebar",
            "close",
            "maintenance",
            "subagents",
            "tasks",
            "threads",
            "agents",
            "goal",
            "copy",
            "export",
            "diff",
            "mention",
            "status",
            "context",
            "pwd",
            "cd",
            "plugins",
            "remote",
            "mcp",
            "hooks",
            "raw",
            "theme",
            "statusline",
            "title",
            "tui",
            "vim",
            "config",
            "keymap",
            "presets",
            "memories",
            "warnings",
            "ps",
            "stop",
            "clear",
            "exit"
        ]
    );
}

#[test]
fn availability_follows_the_spec() {
    let during_task: Vec<&str> = BUILTINS
        .iter()
        .map(|(c, _)| *c)
        .filter(|command| command.during_task)
        .map(|command| command.name)
        .collect();
    assert_eq!(
        during_task,
        [
            "advisor",
            "advisor-off",
            "advisor-manual",
            "advisor-settings",
            "advisor-stats",
            // A running turn takes the model at its next step.
            "model",
            "effort",
            "providers",
            "permissions",
            "approve",
            "skills",
            "rename",
            "archive",
            "compression",
            "control",
            "review",
            "side",
            "sidebar",
            "close",
            "subagents",
            "tasks",
            "threads",
            "agents",
            "goal",
            "copy",
            "diff",
            "mention",
            "status",
            "context",
            "pwd",
            "plugins",
            "mcp",
            "hooks",
            "raw",
            "theme",
            "statusline",
            "title",
            "tui",
            "vim",
            "config",
            "keymap",
            "presets",
            "memories",
            "warnings",
            "ps",
            "stop",
            "exit"
        ]
    );
    let needs_session: Vec<&str> = BUILTINS
        .iter()
        .map(|(c, _)| *c)
        .filter(|command| command.needs_session)
        .map(|command| command.name)
        .collect();
    assert_eq!(
        needs_session,
        [
            "advisor",
            "advisor-off",
            "advisor-manual",
            "model",
            "effort",
            "mode",
            "plan",
            "role",
            "permissions",
            "rename",
            "compact",
            "control",
            "goal",
            "status",
            "context"
        ]
    );
    let inline_args: Vec<&str> = BUILTINS
        .iter()
        .map(|(c, _)| *c)
        .filter(|command| command.inline_args)
        .map(|command| command.name)
        .collect();
    assert_eq!(
        inline_args,
        [
            "advisor-manual",
            "model",
            "effort",
            "providers",
            "plan",
            "role",
            "permissions",
            "skills",
            "rename",
            "new",
            "resume",
            "fork",
            "compression",
            "control",
            "review",
            "side",
            "goal",
            "export",
            "pwd",
            "cd",
            "remote",
            "mcp",
            "raw",
            "statusline",
            "title",
            "config",
            "keymap",
            "clear"
        ]
    );
}

#[test]
fn a_prefix_is_a_case_insensitive_subsequence_of_an_enabled_command() {
    assert!(has_prefix("mo", &[]));
    assert!(has_prefix("MCP", &[]));
    assert!(has_prefix("rsm", &[]));
    assert!(has_prefix("qu", &[]));
    assert!(!has_prefix("zz", &[]));
    assert!(!has_prefix("rsm", &["resume", "rename"]));
    assert!(!has_prefix("qu", &["exit"]));
    assert!(has_prefix("setup-default", &[]));
    assert!(!has_prefix("setup-default", &["setup-default-sandbox"]));
}

/// The chat and what it sent, for the commands' own tests too.
pub(super) mod session;
mod workspace;

#[test]
fn command_spellings_and_settings_pages_keep_their_dispatch_owner() {
    let mut inventory = Vec::new();
    for &(command, _) in BUILTINS {
        for spelling in command.names() {
            let text = format!("/{spelling}");
            let ParsedInput::Command(parsed, _) = parse_input(&text) else {
                panic!("{text} did not parse as a command");
            };
            assert_eq!(parsed.name, command.name);
            assert!(has_prefix(spelling, &[]));
        }
        let pages: Vec<_> = settings_pages()
            .iter()
            .filter(|page| page.command == command)
            .map(|page| page.id)
            .collect();
        inventory.push(format!(
            "{} | {} | {} | {}",
            command.name,
            command.aliases.join(", "),
            if super::side::side_commands(false).contains(&command.name) {
                "main + side"
            } else if super::side::side_commands(true).contains(&command.name) {
                "main + saved side"
            } else {
                "main"
            },
            if pages.is_empty() {
                "-".into()
            } else {
                pages.join(", ")
            }
        ));
    }
    insta::assert_snapshot!("command_owners", inventory.join("\n"));
}

#[test]
fn a_prompt_is_a_titled_page_with_the_keys_at_the_bottom() {
    use crate::commands::prompt::PromptView;
    use crate::render::renderable::Renderable;
    use ratatui::buffer::Buffer;
    let (sender, _events) = std::sync::mpsc::channel();
    let tx = crate::app_event::AppEventSender::new(sender);
    let mut view = PromptView::new(
        "Rename session",
        "Type a name",
        tx,
        Box::new(|_tx, _name| {}),
    )
    .with_subtitle("The title the session is listed under.");
    view.set_text("Old title");
    view.set_suggestion(Some("Fix the login timeout".to_string()));
    let width = 80;
    let area = ratatui::layout::Rect::new(0, 0, width, view.desired_height(width));
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let screen = (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(screen.contains("Rename session"), "{screen}");
    assert!(
        screen.contains("The title the session is listed under."),
        "{screen}"
    );
    assert!(screen.contains("Old title"), "{screen}");
    assert!(
        screen.contains("Suggested: Fix the login timeout"),
        "{screen}"
    );
    assert!(screen.contains("esc back"), "{screen}");
    assert!(screen.contains("tab use suggestion"), "{screen}");
    assert!(screen.contains("enter confirm"), "{screen}");
}

#[test]
fn the_prompt_cursor_sits_on_the_field_not_the_subtitle() {
    use crate::commands::prompt::PromptView;
    use crate::render::renderable::Renderable;
    use ratatui::buffer::Buffer;
    let (sender, _events) = std::sync::mpsc::channel();
    let tx = crate::app_event::AppEventSender::new(sender);
    let mut view = PromptView::new(
        "Rename session",
        "Type a name",
        tx,
        Box::new(|_tx, _name| {}),
    )
    .with_subtitle("The title the session is listed under.");
    view.set_text("Old title");
    let width = 80;
    let area = ratatui::layout::Rect::new(0, 0, width, view.desired_height(width));
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let (x, y) = view.cursor_pos(area).expect("cursor");
    let row: String = (0..area.width)
        .map(|column| buf[(column, y)].symbol().to_string())
        .collect();
    assert!(row.contains("Old title"), "cursor at ({x}, {y}) on {row:?}");
    assert!(x > 0 && x < width, "{x}");
}

#[test]
fn the_prompt_field_carries_its_marker_without_a_subtitle() {
    use crate::commands::prompt::PromptView;
    use crate::render::renderable::Renderable;
    use ratatui::buffer::Buffer;
    let (sender, _events) = std::sync::mpsc::channel();
    let tx = crate::app_event::AppEventSender::new(sender);
    let mut view = PromptView::new(
        "Rename session",
        "Type a name",
        tx,
        Box::new(|_tx, _name| {}),
    );
    view.set_text("Old title");
    let width = 80;
    let area = ratatui::layout::Rect::new(0, 0, width, view.desired_height(width));
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let (_, y) = view.cursor_pos(area).expect("cursor");
    let row: String = (0..area.width)
        .map(|column| buf[(column, y)].symbol().to_string())
        .collect();
    assert!(row.contains("› Old title"), "{row:?}");
    assert!(row.contains("Old title"), "{row:?}");
}
