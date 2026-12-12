// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Every action's spec, in [`Action`]'s order: its context, its name in
//! `tui.keymap`, what it does and its default keys (Codex's built-in
//! defaults, `keymap.rs` and `leader_defaults.rs`).

use super::actions::{Action, ActionSpec, Context};

macro_rules! action {
    ($action:ident, $context:ident, $name:literal, $description:literal, [$($key:literal),*]) => {
        action!($action, $context, $name, $description, [$($key),*], false)
    };
    ($action:ident, $context:ident, $name:literal, $description:literal, [$($key:literal),*], empty_composer_only) => {
        action!($action, $context, $name, $description, [$($key),*], true)
    };
    ($action:ident, $context:ident, $name:literal, $description:literal, [$($key:literal),*], $empty:literal) => {
        ActionSpec {
            action: Action::$action,
            context: Context::$context,
            name: $name,
            description: $description,
            defaults: &[$($key),*],
            empty_composer_only: $empty,
        }
    };
}

/// Every action, in [`Action`]'s order.
#[rustfmt::skip]
pub(crate) static ACTIONS: [ActionSpec; 164] = [
    action!(
        Leader,
        Global,
        "leader",
        "The key that starts a leader chord (`leader p`)",
        ["ctrl-x"]
    ),
    action!(
        OpenTranscript,
        Global,
        "open_transcript",
        "Show the conversation in detail (Fullscreen) or open the transcript (Scrollback)",
        ["ctrl-t"]
    ),
    action!(
        FindTranscript,
        Global,
        "find_transcript",
        "Find text in the conversation",
        ["f3"]
    ),
    action!(
        FocusActivity,
        Global,
        "focus_activity",
        "Focus the tool calls' groups to open or close them",
        ["f4"]
    ),
    action!(
        SelectTranscript,
        Global,
        "select_transcript",
        "Select in the conversation with the keys (Fullscreen)",
        ["leader ["]
    ),
    action!(
        FocusPaneLeft,
        Global,
        "focus_pane_left",
        "Return to the main conversation from a side conversation or a subagent",
        ["leader left"]
    ),
    action!(
        FocusPaneRight,
        Global,
        "focus_pane_right",
        "Focus the side conversation",
        ["leader right"]
    ),
    action!(
        ToggleSideConversation,
        Global,
        "toggle_side_conversation",
        "Switch between the main and the side conversation",
        ["ctrl-/", "leader tab"]
    ),
    action!(FocusSidebarTabs, Global, "focus_sidebar_tabs", "Open the sidebar chooser", ["leader s"]),
    action!(SidebarUp, Global, "sidebar_up", "Switch to the previous sidebar tab", ["leader up"]),
    action!(SidebarDown, Global, "sidebar_down", "Switch to the next sidebar tab", ["leader down"]),
    action!(CloseSidebarTab, Global, "close_sidebar_tab", "Close the selected sidebar tab", ["leader w"]),
    action!(
        MoveDividerLeft,
        Global,
        "move_divider_left",
        "Move the panes' divider left: the side pane grows (Fullscreen)",
        ["leader <"]
    ),
    action!(
        MoveDividerRight,
        Global,
        "move_divider_right",
        "Move the panes' divider right: the side pane shrinks (Fullscreen)",
        ["leader >"]
    ),
    action!(
        EqualizePaneWidths,
        Global,
        "equalize_pane_widths",
        "Give the two panes equal widths (Fullscreen)",
        ["leader ="]
    ),
    action!(
        TogglePaneZoom,
        Global,
        "toggle_pane_zoom",
        "The focused pane alone, or both again (Fullscreen)",
        ["leader z"]
    ),
    action!(
        HidePane,
        Global,
        "hide_pane",
        "Close the side conversation, or leave the subagent shown",
        ["leader x"]
    ),
    action!(
        OpenAgents,
        Global,
        "open_agents",
        "Open the command center (Left on an empty composer opens it too)",
        []
    ),
    action!(
        OpenTasks,
        Global,
        "open_tasks",
        "Open background tasks",
        ["leader t"]
    ),
    action!(
        InterruptTurn,
        Chat,
        "interrupt_turn",
        "Interrupt the running turn",
        ["esc"]
    ),
    action!(
        EditPrevious,
        Chat,
        "edit_previous",
        "Twice on an empty composer: edit an earlier message",
        ["esc"]
    ),
    action!(
        EditQueuedMessage,
        Chat,
        "edit_queued_message",
        "Answer optional questions, then edit the latest queued input",
        ["shift-left", "alt-up"]
    ),
    action!(PromptStackBack, Chat, "prompt_stack_back", "Return to the previous optional question or the draft", ["shift-right", "alt-down"]),
    action!(SkipQuestion, Chat, "skip_question", "Skip the current optional question", ["ctrl-]"]),
    action!(Copy, Chat, "copy", "Copy the selection or last answer", ["ctrl-o"]),
    action!(ClearTerminal, Chat, "clear_terminal", "Clear the display and keep the session", ["ctrl-l"]),
    action!(ToggleRawOutput, Chat, "toggle_raw_output", "Toggle raw output", ["alt-r"]),
    action!(OpenWarnings, Chat, "open_warnings", "Open warnings", ["f2"]),
    action!(
        ToggleThinking,
        Chat,
        "toggle_thinking",
        "Expand or collapse every thinking",
        []
    ),
    action!(
        OpenPresets,
        Chat,
        "open_presets",
        "Open the presets",
        ["leader p"]
    ),
    action!(
        CycleMode,
        Chat,
        "cycle_mode",
        "Switch between the default and the plan mode",
        ["shift-tab"]
    ),
    action!(
        ReasoningDown,
        Chat,
        "reasoning_down",
        "Lower the reasoning effort by a level",
        ["alt-,", "shift-down"]
    ),
    action!(
        ReasoningUp,
        Chat,
        "reasoning_up",
        "Raise the reasoning effort by a level",
        ["alt-.", "shift-up"]
    ),
    action!(Submit, Composer, "submit", "Send the message", ["enter"]),
    action!(
        Queue,
        Composer,
        "queue",
        "While a turn runs: queue the message for after it",
        ["tab"]
    ),
    action!(
        HistoryPrevious,
        Composer,
        "history_previous",
        "The previous message sent",
        ["up", "ctrl-p"]
    ),
    action!(
        HistoryNext,
        Composer,
        "history_next",
        "The next message sent",
        ["down", "ctrl-n"]
    ),
    action!(
        PasteImage,
        Composer,
        "paste_image",
        "Attach the clipboard's image to the message (Ctrl+Alt+V for WSL, whose terminal pastes text with Ctrl+V)",
        ["ctrl-v", "ctrl-alt-v"]
    ),
    action!(
        ExternalEditor,
        Composer,
        "external_editor",
        "Edit the draft in the external editor (VISUAL, else EDITOR)",
        ["ctrl-g"]
    ),
    action!(
        HistorySearch,
        Composer,
        "history_search",
        "Search the messages sent, this run's and earlier sessions'",
        ["ctrl-r"]
    ),
    action!(
        HistorySearchForward,
        Composer,
        "history_search_forward",
        "Find a newer match while searching input history",
        ["ctrl-s"]
    ),
    #[cfg(windows)]
    action!(Undo, Composer, "undo", "Undo the last edit", ["ctrl-z", "f7"]),
    #[cfg(target_os = "macos")]
    action!(Undo, Composer, "undo", "Undo the last edit", ["alt-z", "super-z", "f7"]),
    #[cfg(not(any(windows,target_os="macos")))]
    action!(Undo, Composer, "undo", "Undo the last edit", ["alt-z", "f7"]),
    #[cfg(windows)]
    action!(Redo, Composer, "redo", "Redo the last edit", ["ctrl-shift-z", "shift-f7"]),
    #[cfg(target_os = "macos")]
    action!(Redo, Composer, "redo", "Redo the last edit", ["alt-shift-z", "super-shift-z", "shift-f7"]),
    #[cfg(not(any(windows,target_os="macos")))]
    action!(Redo, Composer, "redo", "Redo the last edit", ["alt-shift-z", "shift-f7"]),
    action!(
        ShowShortcuts,
        Composer,
        "show_shortcuts",
        "On an empty composer: show or hide the shortcuts",
        ["?"],
        empty_composer_only
    ),
    action!(
        PreviousAgent,
        Composer,
        "previous_agent",
        "On an empty composer: show the previous of the session and its subagents",
        ["alt-left"],
        empty_composer_only
    ),
    action!(
        NextAgent,
        Composer,
        "next_agent",
        "On an empty composer: show the next of the session and its subagents",
        ["alt-right"],
        empty_composer_only
    ),
    action!(InsertNewline, Editor, "insert_newline", "A new line", ["ctrl-j", "ctrl-m", "enter", "shift-enter", "alt-enter"]),
    action!(MoveLeft, Editor, "move_left", "Move left", ["left", "ctrl-b"]),
    action!(MoveRight, Editor, "move_right", "Move right", ["right", "ctrl-f"]),
    action!(MoveUp, Editor, "move_up", "Move up", ["up", "ctrl-p"]),
    action!(MoveDown, Editor, "move_down", "Move down", ["down", "ctrl-n"]),
    action!(MoveWordLeft, Editor, "move_word_left", "Move to the previous word", ["alt-b", "alt-left", "ctrl-left"]),
    action!(MoveWordRight, Editor, "move_word_right", "Move past the next word", ["alt-f", "alt-right", "ctrl-right"]),
    action!(MoveLineStart, Editor, "move_line_start", "Move to the line's start", ["home", "ctrl-a"]),
    action!(MoveLineEnd, Editor, "move_line_end", "Move to the line's end", ["end", "ctrl-e"]),
    action!(DeleteBackward, Editor, "delete_backward", "Delete the previous character", ["backspace", "shift-backspace", "ctrl-h"]),
    action!(DeleteForward, Editor, "delete_forward", "Delete the next character", ["delete", "shift-delete", "ctrl-d"]),
    action!(DeleteBackwardWord, Editor, "delete_backward_word", "Delete the previous word", ["alt-backspace", "ctrl-backspace", "ctrl-shift-backspace", "ctrl-w", "ctrl-alt-h"]),
    action!(DeleteForwardWord, Editor, "delete_forward_word", "Delete the next word", ["alt-delete", "ctrl-delete", "ctrl-shift-delete", "alt-d"]),
    #[cfg(target_os = "macos")]
    action!(KillLineStart, Editor,"kill_line_start","Delete to the line's start",["ctrl-u","super-backspace"]),
    #[cfg(not(target_os = "macos"))]
    action!(KillLineStart, Editor, "kill_line_start", "Delete to the line's start", ["ctrl-u"]),
    action!(KillLineEnd, Editor, "kill_line_end", "Delete to the line's end", ["ctrl-k"]),
    action!(KillLine, Editor, "kill_line", "Cut the entire current line", []),
    action!(Yank, Editor, "yank", "Put back what was deleted last", ["ctrl-y"]),
    action!(
        TranscriptPageUp,
        Transcript,
        "page_up",
        "Scroll the conversation up a page",
        ["page-up"]
    ),
    action!(
        TranscriptPageDown,
        Transcript,
        "page_down",
        "Scroll the conversation down a page",
        ["page-down"]
    ),
    action!(
        TranscriptTop,
        Transcript,
        "jump_top",
        "Go to the conversation's start",
        ["ctrl-home", "alt-<", "alt-shift-,"]
    ),
    action!(
        TranscriptBottom,
        Transcript,
        "jump_bottom",
        "Go to the latest output",
        ["ctrl-end", "alt->", "alt-shift-."]
    ),
    action!(
        StartSelection,
        Transcript,
        "start_selection",
        "Start selecting at the view's first row",
        ["ctrl-space"]
    ),
    action!(
        ScrollUp,
        Pager,
        "scroll_up",
        "Scroll up a line",
        ["up", "k"]
    ),
    action!(
        ScrollDown,
        Pager,
        "scroll_down",
        "Scroll down a line",
        ["down", "j"]
    ),
    action!(
        PageUp,
        Pager,
        "page_up",
        "Scroll up a page",
        ["page-up", "shift-space", "ctrl-b"]
    ),
    action!(
        PageDown,
        Pager,
        "page_down",
        "Scroll down a page",
        ["page-down", "space", "ctrl-f"]
    ),
    action!(
        HalfPageUp,
        Pager,
        "half_page_up",
        "Scroll up half a page",
        ["ctrl-u"]
    ),
    action!(
        HalfPageDown,
        Pager,
        "half_page_down",
        "Scroll down half a page",
        ["ctrl-d"]
    ),
    action!(JumpTop, Pager, "jump_top", "Go to the start", ["home"]),
    action!(JumpBottom, Pager, "jump_bottom", "Go to the end", ["end"]),
    action!(Close, Pager, "close", "Close the pager", ["q", "esc"]),
    action!(
        CloseTranscript,
        Pager,
        "close_transcript",
        "Show the transcript in detail, then close it",
        ["ctrl-t"]
    ),
    action!(
        AgentsSearch,
        Agents,
        "search",
        "Search the sessions' titles",
        ["f3", "/"]
    ),
    action!(
        AgentsNewTask,
        Agents,
        "new_task",
        "Start a new session",
        ["n"]
    ),
    action!(
        AgentsNewWorktree,
        Agents,
        "new_worktree",
        "Start a new session in a new worktree",
        ["w"]
    ),
    action!(AgentsResume, Agents, "resume", "Open the resume picker", ["o"]),
    action!(AgentsFork, Agents, "fork", "Fork the session", ["f"]),
    action!(AgentsRename, Agents, "rename", "Rename the session", ["r"]),
    action!(
        AgentsStop,
        Agents,
        "stop",
        "Interrupt the session's turn",
        ["x"]
    ),
    action!(
        AgentsPin,
        Agents,
        "toggle_pin",
        "Pin the session, or unpin it",
        ["p"]
    ),
    action!(AgentsHide, Agents, "hide", "Hide the session", ["h"]),
    action!(
        AgentsChildren,
        Agents,
        "children",
        "Select the session's subagents and reviews",
        ["c"]
    ),
    action!(
        AgentsArchive,
        Agents,
        "archive",
        "Archive the session, or restore it under Archived",
        ["a"]
    ),
    action!(
        AgentsDelete,
        Agents,
        "delete",
        "Delete the session",
        ["backspace"]
    ),
    action!(
        AgentsToggleGrouping,
        Agents,
        "toggle_grouping",
        "Group by project, directory, status or model",
        ["g"]
    ),
    action!(VimEnterInsert, VimNormal, "enter_insert", "Enter insert", ["i", "insert"]),
    action!(VimAppendAfterCursor, VimNormal, "append_after_cursor", "Append after cursor", ["a"]),
    action!(VimAppendLineEnd, VimNormal, "append_line_end", "Append line end", ["shift-a"]),
    action!(VimInsertLineStart, VimNormal, "insert_line_start", "Insert line start", ["shift-i"]),
    action!(VimOpenLineBelow, VimNormal, "open_line_below", "Open line below", ["o"]),
    action!(VimOpenLineAbove, VimNormal, "open_line_above", "Open line above", ["shift-o"]),
    action!(VimEnterReplaceMode, VimNormal, "enter_replace_mode", "Enter replace mode", ["shift-r"]),
    action!(VimMoveLeft, VimNormal, "move_left", "Move left", ["h", "left"]),
    action!(VimMoveRight, VimNormal, "move_right", "Move right", ["l", "right"]),
    action!(VimMoveUp, VimNormal, "move_up", "Move up", ["k", "up"]),
    action!(VimMoveDown, VimNormal, "move_down", "Move down", ["j", "down"]),
    action!(VimMoveWordForward, VimNormal, "move_word_forward", "Move word forward", ["w"]),
    action!(VimMoveWordBackward, VimNormal, "move_word_backward", "Move word backward", ["b"]),
    action!(VimMoveWordEnd, VimNormal, "move_word_end", "Move word end", ["e"]),
    action!(VimMoveLineStart, VimNormal, "move_line_start", "Move line start", ["0"]),
    action!(VimMoveLineEnd, VimNormal, "move_line_end", "Move line end", ["$"]),
    action!(VimFindForward, VimNormal, "find_forward", "Find forward", ["f"]),
    action!(VimFindBackward, VimNormal, "find_backward", "Find backward", ["shift-f"]),
    action!(VimTillForward, VimNormal, "till_forward", "Till forward", ["t"]),
    action!(VimTillBackward, VimNormal, "till_backward", "Till backward", ["shift-t"]),
    action!(VimJumpTop, VimNormal, "jump_top", "Jump top", ["g g"]),
    action!(VimJumpBottom, VimNormal, "jump_bottom", "Jump bottom", ["shift-g"]),
    action!(VimDeleteChar, VimNormal, "delete_char", "Delete char", ["x"]),
    action!(VimReplaceChar, VimNormal, "replace_char", "Replace char", ["r"]),
    action!(VimRepeatLastChange, VimNormal, "repeat_last_change", "Repeat last change", ["."]),
    action!(VimSubstituteChar, VimNormal, "substitute_char", "Substitute char", ["s"]),
    action!(VimDeleteToLineEnd, VimNormal, "delete_to_line_end", "Delete to line end", ["shift-d"]),
    action!(VimChangeToLineEnd, VimNormal, "change_to_line_end", "Change to line end", ["shift-c"]),
    action!(VimYankLine, VimNormal, "yank_line", "Yank line", ["shift-y"]),
    action!(VimPasteBefore, VimNormal, "paste_before", "Paste before", ["shift-p"]),
    action!(VimDeleteCharBackward, VimNormal, "delete_char_backward", "Delete char backward", ["shift-x"]),
    action!(VimSubstituteLine, VimNormal, "substitute_line", "Substitute line", ["shift-s"]),
    action!(VimPasteAfter, VimNormal, "paste_after", "Paste after", ["p"]),
    action!(VimStartDeleteOperator, VimNormal, "start_delete_operator", "Start delete operator", ["d"]),
    action!(VimStartYankOperator, VimNormal, "start_yank_operator", "Start yank operator", ["y"]),
    action!(VimStartChangeOperator, VimNormal, "start_change_operator", "Start change operator", ["c"]),
    action!(VimUndo, VimNormal, "undo", "Undo", ["u"]),
    action!(VimRedo, VimNormal, "redo", "Redo", ["ctrl-r"]),
    action!(VimCancelOperator, VimNormal, "cancel_operator", "Cancel operator", ["esc"]),
    action!(VimOperatorDeleteLine, VimOperator, "delete_line", "Delete line", ["d"]),
    action!(VimOperatorYankLine, VimOperator, "yank_line", "Yank line", ["y"]),
    action!(VimOperatorMotionLeft, VimOperator, "motion_left", "Motion left", ["h"]),
    action!(VimOperatorMotionRight, VimOperator, "motion_right", "Motion right", ["l"]),
    action!(VimOperatorMotionUp, VimOperator, "motion_up", "Motion up", ["k"]),
    action!(VimOperatorMotionDown, VimOperator, "motion_down", "Motion down", ["j"]),
    action!(VimOperatorMotionWordForward, VimOperator, "motion_word_forward", "Motion word forward", ["w"]),
    action!(VimOperatorMotionWordBackward, VimOperator, "motion_word_backward", "Motion word backward", ["b"]),
    action!(VimOperatorMotionWordEnd, VimOperator, "motion_word_end", "Motion word end", ["e"]),
    action!(VimOperatorMotionLineStart, VimOperator, "motion_line_start", "Motion line start", ["0"]),
    action!(VimOperatorMotionLineEnd, VimOperator, "motion_line_end", "Motion line end", ["$"]),
    action!(VimOperatorMotionFindForward, VimOperator, "motion_find_forward", "Motion find forward", ["f"]),
    action!(VimOperatorMotionFindBackward, VimOperator, "motion_find_backward", "Motion find backward", ["shift-f"]),
    action!(VimOperatorMotionTillForward, VimOperator, "motion_till_forward", "Motion till forward", ["t"]),
    action!(VimOperatorMotionTillBackward, VimOperator, "motion_till_backward", "Motion till backward", ["shift-t"]),
    action!(VimOperatorMotionJumpTop, VimOperator, "motion_jump_top", "Motion jump top", ["g g"]),
    action!(VimOperatorMotionJumpBottom, VimOperator, "motion_jump_bottom", "Motion jump bottom", ["shift-g"]),
    action!(VimOperatorSelectInnerTextObject, VimOperator, "select_inner_text_object", "Select inner text object", ["i"]),
    action!(VimOperatorSelectAroundTextObject, VimOperator, "select_around_text_object", "Select around text object", ["a"]),
    action!(VimOperatorCancel, VimOperator, "cancel", "Cancel", ["esc"]),
    action!(VimObjectWord, VimTextObject, "word", "Word", ["w"]),
    action!(VimObjectBigWord, VimTextObject, "big_word", "Big word", ["shift-w"]),
    action!(VimObjectParentheses, VimTextObject, "parentheses", "Parentheses", ["(", ")", "b"]),
    action!(VimObjectBrackets, VimTextObject, "brackets", "Brackets", ["[", "]"]),
    action!(VimObjectBraces, VimTextObject, "braces", "Braces", ["{", "}", "shift-b"]),
    action!(VimObjectDoubleQuote, VimTextObject, "double_quote", "Double quote", ["\""]),
    action!(VimObjectSingleQuote, VimTextObject, "single_quote", "Single quote", ["'"]),
    action!(VimObjectBacktick, VimTextObject, "backtick", "Backtick", ["`"]),
    action!(VimObjectCancel, VimTextObject, "cancel", "Cancel", ["esc"]),
    action!(VimSearchForward, VimSearch, "forward", "Search forward", ["/"]),
    action!(VimSearchBackward, VimSearch, "backward", "Search backward", ["?"]),
    action!(VimSearchNext, VimSearch, "next", "Next match", ["n"]),
    action!(VimSearchPrevious, VimSearch, "previous", "Previous match", ["shift-n"]),
    action!(ToggleVimMode, Global, "toggle_vim_mode", "Toggle Vim editing for this TUI", []),
];
