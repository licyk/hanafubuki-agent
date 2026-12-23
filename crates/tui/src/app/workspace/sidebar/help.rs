//! Keyboard and pointer reference for the sidebar's chooser, tabs and readers.

use ratatui::crossterm::event::KeyCode;
use ratatui::style::Stylize;
use ratatui::text::Line;

use crate::footer_hint::{Footer, Hint};
use crate::key_hint;
use crate::keymap::{self, Action, Binding};
use crate::pager_overlay::Overlay;
use crate::shortcut_help::{self, Group, Shortcut};

pub(super) fn overlay() -> Overlay {
    Overlay::new_static_with_footer(
        |width| {
            let mut lines = vec![Line::from("Sidebar shortcuts".bold()), Line::default()];
            lines.extend(shortcut_help::group_lines(&groups(), width));
            lines
        },
        "Sidebar help".to_owned(),
        |width| {
            Footer::fit_keys(
                vec![
                    Hint::key("esc", "close help", Some(key_hint::plain(KeyCode::Esc)), 9)
                        .grouped(),
                    Hint::keys(
                        [
                            ("↑", key_hint::plain(KeyCode::Up)),
                            ("↓", key_hint::plain(KeyCode::Down)),
                        ],
                        "scroll",
                        6,
                    ),
                ],
                width,
                u16::MAX,
            )
        },
    )
}

fn groups() -> Vec<Group> {
    vec![
        chooser_group(),
        panes_group(),
        chats_group(),
        subagents_group(),
        files_group(),
        selection_group(),
        closing_group(),
    ]
}

fn key(keys: &str, description: &'static str) -> Shortcut {
    Shortcut {
        key: keys.to_string(),
        action: description,
    }
}

/// A line of the reference that has no key: its text sits where the
/// actions of its group align.
fn note(text: &'static str) -> Shortcut {
    Shortcut {
        key: String::new(),
        action: text,
    }
}

/// Adds `action`'s bindings to `group` under `description`, when it is
/// bound.
fn bound(group: &mut Group, action: Action, description: &'static str) {
    let keymap = keymap::current();
    let mut labels = Vec::new();
    for binding in keymap.bindings(action) {
        // The composer handles submission and queuing before its text editor sees the key.
        if action == Action::InsertNewline
            && [Action::Submit, Action::Queue]
                .iter()
                .any(|action| keymap.bindings(*action).contains(binding))
        {
            continue;
        }
        match binding {
            Binding::Leader(key) => {
                for leader in keymap.bindings(Action::Leader) {
                    labels.push(format!("{} {}", leader.spec(), key.spec()));
                }
            }
            binding => labels.push(binding.spec()),
        }
    }
    if !labels.is_empty() {
        group.entries.push(Shortcut {
            key: labels.join(" or "),
            action: description,
        });
    }
}

fn chooser_group() -> Group {
    Group {
        title: "Open in sidebar",
        entries: vec![
            key("/sidebar or +", "Open the chooser."),
            key("↑/↓ or k/j", "Select a row. Enter or a click opens it."),
            key(
                "PgUp/PgDn",
                "Move a page. Home/End selects the first or last row.",
            ),
            key(
                "Wheel",
                "Scroll the list. Click a visible entry to open it.",
            ),
            key(
                "p",
                "Show the selected file’s full path. Scroll to read it. Esc, p or Enter returns.",
            ),
            key(
                "Esc",
                "Return to the last visited tab, or hide the chooser when no tab was visited.",
            ),
        ],
    }
}

fn panes_group() -> Group {
    let mut group = Group {
        title: "Tabs and panes",
        entries: vec![
            key(
                "Click a tab",
                "Switch to it. Use ‹ and › for tabs beyond the strip, or scroll the wheel over a tab.",
            ),
            key(
                "←/→",
                "Switch tabs from the chooser or an idle file reader.",
            ),
            key(
                "Click a pane",
                "Give it keyboard focus. Drag the divider to resize the panes.",
            ),
        ],
    };
    for (action, label) in [
        (
            Action::ShowShortcuts,
            "Show this help from the chooser, a reader or an empty docked composer.",
        ),
        (Action::Close, "Close this help and return to the sidebar."),
        (
            Action::FocusSidebarTabs,
            "Open the chooser from a conversation.",
        ),
        (
            Action::SidebarUp,
            "Switch to the previous tab while the sidebar has focus.",
        ),
        (
            Action::SidebarDown,
            "Switch to the next tab while the sidebar has focus.",
        ),
        (Action::FocusPaneLeft, "Focus the main pane."),
        (Action::FocusPaneRight, "Focus the sidebar."),
        (
            Action::ToggleSideConversation,
            "Switch pane focus, or open the chooser when the sidebar is hidden.",
        ),
        (Action::MoveDividerLeft, "Widen the sidebar."),
        (Action::MoveDividerRight, "Narrow the sidebar."),
        (
            Action::EqualizePaneWidths,
            "Make the panes as close to equal width as they fit.",
        ),
        (
            Action::TogglePaneZoom,
            "Zoom the focused pane or restore the split.",
        ),
        (
            Action::HidePane,
            "Hide a docked sidebar and return to the main conversation.",
        ),
    ] {
        bound(&mut group, action, label);
    }
    group
        .entries
        .push(note("Below 100 columns the focused pane fills the screen."));
    group
}

fn chats_group() -> Group {
    let mut group = Group {
        title: "Side chats",
        entries: vec![
            key(
                "New side chat",
                "Start a saved chat after the first message in the main conversation.",
            ),
            key(
                "Side chats",
                "Reopen a chat belonging to this parent. Each open chat keeps its draft and running turn when you switch tabs.",
            ),
            key(
                "/side [message]",
                "Resume a side chat. A message starts a new temporary chat.",
            ),
            key("Esc", "Return to the chooser from an empty, idle docked chat."),
        ],
    };
    for (action, label) in [
        (
            Action::Submit,
            "Send the draft, or use it to steer a running turn.",
        ),
        (
            Action::Queue,
            "Queue the draft for after the running turn. In an idle chat this sends it immediately.",
        ),
        (Action::InsertNewline, "Insert a line break in the draft."),
        (
            Action::HistorySearch,
            "Search sent messages. Repeat this shortcut or press ↑ for an older match. ↓ or Ctrl+S finds a newer one. Enter keeps the match in the composer. Esc restores your draft.",
        ),
    ] {
        bound(&mut group, action, label);
    }
    group
}

fn subagents_group() -> Group {
    Group {
        title: "Subagents",
        entries: vec![note(
            "Choose an agent to watch its live transcript. Scroll, search or select text there. Esc returns to the chooser when the reader is idle.",
        )],
    }
}

fn files_group() -> Group {
    Group {
        title: "Files",
        entries: vec![
            key(
                "Browse",
                "Open a workspace folder. Choose ../ to go up, or open a file mentioned in the main conversation.",
            ),
            note("Open a text file to read it, or a PNG, JPEG, GIF or WebP file to preview the image."),
            key(
                "j / k",
                "Scroll down or up one row. Home and End jump to the start and end of the file.",
            ),
            key(
                "Tab / Shift+Tab",
                "Select the next or previous link in a text file. Enter or a click opens the link.",
            ),
            key(
                "Esc",
                "Clear a selected link or line highlight, then return to the chooser.",
            ),
        ],
    }
}

fn selection_group() -> Group {
    let mut group = Group {
        title: "Search and selection",
        entries: vec![
            key("↑/↓ or wheel", "Scroll a text file or a watched subagent."),
            key(
                "/",
                "Find text. Type or paste a query and press Enter to read the match.",
            ),
            key(
                "Ctrl+N / Ctrl+P",
                "While searching, move to the next newer or older match.",
            ),
            key(
                "n / Shift+N",
                "After a search in keyboard selection, move to the next older or newer match.",
            ),
        ],
    };
    for (action, label) in [
        (Action::FindTranscript, "Find text in the reader."),
        (Action::TranscriptPageUp, "Read the previous page."),
        (Action::TranscriptPageDown, "Read the next page."),
        (
            Action::StartSelection,
            "Start a selection at the top of the visible text. Extend it with the arrows.",
        ),
        (Action::SelectTranscript, "Enter keyboard selection."),
    ] {
        bound(&mut group, action, label);
    }
    group.entries.extend([
        key(
            "v or Space",
            "Mark text in keyboard selection, then extend with the arrows. V marks whole lines.",
        ),
        key(
            "y or Ctrl+C",
            "Copy the marked text. Drag with the mouse and use Ctrl+C to copy a pointer selection.",
        ),
        key(
            "Esc",
            "Clear the current search or selection before leaving the reader.",
        ),
    ]);
    group
}

fn closing_group() -> Group {
    let mut group = Group {
        title: "Close and archive",
        entries: vec![key(
            "× or middle-click a tab",
            "Close that tab. A closed saved chat can be reopened from Side chats.",
        )],
    };
    bound(
        &mut group,
        Action::CloseSidebarTab,
        "Close the selected tab.",
    );
    group.entries.extend([
        key(
            "Delete",
            "Archive the highlighted chat in the chooser, removing it from Side chats.",
        ),
        note("The confirmation lists what closing or archiving will discard. Cancel is selected first."),
        key(
            "←/→ or Tab",
            "Choose Cancel or Close/Archive. Enter activates the selection. Esc cancels. You can also click a button.",
        ),
    ]);
    group
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    #[test]
    fn the_sidebar_help_keeps_its_footer_at_the_bottom() {
        let mut overlay = overlay();
        let area = Rect::new(0, 0, 80, 12);
        let mut buf = Buffer::empty(area);
        overlay.render(area, &mut buf);
        let bottom = (0..area.width)
            .map(|x| buf[(x, area.y + area.height - 1)].symbol())
            .collect::<String>();
        assert!(bottom.contains("esc close help"), "{bottom}");
        assert!(bottom.contains("↑/↓ scroll"), "{bottom}");
    }
}
