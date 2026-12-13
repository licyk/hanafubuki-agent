//! The terminal interface of the standalone Agent (`hanafubuki-agent`
//! with no command), ported from the Codex TUI: the inline chat, its
//! composer, the status line and the approval and question overlays at
//! `rust-v0.93.0`, and the owned transcript at `57a808a392`, which draws
//! the conversation on the alternate screen in a transcript view with
//! scrolling, selection, search and copying. The transcript's mode is
//! chosen at launch: owned (Fullscreen) by default, or written into the
//! terminal's own scrollback (Scrollback). Its bridge drives the connected server through
//! the application protocol. Before opening the terminal, the command line
//! may show the update prompt (`update_prompt`), from text it words itself.

mod agent_bridge;
mod agents_center;
mod app;
mod app_event;
mod appearance;
mod bottom_pane;
mod breadcrumb;
mod chatwidget;
mod clipboard;
mod color;
mod commands;
mod confirmation;
mod custom_terminal;
mod cwd_prompt;
mod daemon_prompt;
mod diff_render;
mod external_editor;
mod file_search;
mod footer_hint;
mod fuzzy_match;
mod history_cell;
mod insert_history;
mod interaction;
mod interface;
pub use hanafubuki_agent_app_server_protocol::maintenance::MaintenanceAction as TuiMaintenanceAction;
mod key_hint;
mod keymap;
mod line_truncation;
mod markdown;
mod markdown_render;
mod markdown_stream;
mod mention_codec;
mod mentions;
mod mermaid;
mod model_facts;
mod motion;
mod pager_overlay;
mod plugins;
mod render;
mod report_view;
mod resume_picker;
mod section_tabs;
mod settings_center;
mod shimmer;
mod shortcut_help;
mod sidebar_files;
mod split_pane;
mod status_indicator_widget;
mod streaming;
mod style;
mod table_detect;
mod tasks;
mod terminal_detection;
mod terminal_hyperlinks;
mod terminal_palette;
#[cfg(test)]
mod test_support;
mod text_formatting;
mod text_selection;
mod transcript_mode;
mod transcript_view;
mod tui;
mod tui_state;
mod ui_consts;
mod update_notice;
mod update_prompt;
mod user_message;
mod welcome;
mod wrapping;

pub use agent_bridge::backend::remote::over_connection as backend_over_connection;
pub use agent_bridge::backend::{
    AgentBackend as TuiBackend, BackendFuture as TuiBackendFuture,
    LoadedSession as TuiLoadedSession, ResumeBackend as TuiResumeBackend,
    ReviewRun as TuiReviewRun, TurnBackend as TuiTurnBackend,
};
pub use daemon_prompt::DaemonRestart;
pub use interface::{
    run, run_connecting, run_with_plugins, TuiClient, TuiEvents, TuiExit, TuiExitSession,
    TuiLocalCliVersion, TuiLocalDaemon, TuiOptions, TuiResume, TuiStartup,
};
pub use update_notice::{TuiUpdateNotice, TuiUpdateNotifier};
pub use update_prompt::{update_prompt, TuiUpdateChoice, TuiUpdatePrompt};
pub use user_message::{ImageSource, MessageImage, UserMessage};
