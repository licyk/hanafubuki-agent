// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Who owns the transcript for the life of the process, chosen at launch:
//! the interface, drawing it on the alternate screen (owned), or the
//! terminal, whose scrollback the finished cells are written into.
//!
//! `auto` keeps the alternate screen off only for Terminal.app over SSH
//! (Codex's rule, from the same probe of the terminal's identity): its
//! alternate screen does not keep what is written into the scrollback on
//! leaving it. Every other terminal over SSH takes the alternate screen as
//! it does locally.

use hanafubuki_agent_settings_types::{AgentAlternateScreen, AgentTuiPreferences};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TranscriptMode {
    Owned,
    Terminal,
}

impl TranscriptMode {
    /// Apply the launch overrides before the terminal thread needs a viewport.
    pub(crate) fn requested(
        preferences: &AgentTuiPreferences,
        no_alt_screen: bool,
    ) -> AgentAlternateScreen {
        if preferences.fullscreen_transcript && !no_alt_screen {
            preferences.alternate_screen
        } else {
            AgentAlternateScreen::Never
        }
    }

    pub(crate) fn resolve(
        setting: AgentAlternateScreen,
        terminal_app_over_ssh: impl FnOnce() -> bool,
    ) -> Self {
        match setting {
            AgentAlternateScreen::Always => Self::Owned,
            AgentAlternateScreen::Never => Self::Terminal,
            AgentAlternateScreen::Auto if terminal_app_over_ssh() => Self::Terminal,
            AgentAlternateScreen::Auto => Self::Owned,
        }
    }

    pub(crate) fn is_owned(self) -> bool {
        self == Self::Owned
    }
}

/// Whether the process runs in an SSH session.
pub(crate) fn is_ssh_session() -> bool {
    std::env::var_os("SSH_TTY").is_some() || std::env::var_os("SSH_CONNECTION").is_some()
}

#[cfg(test)]
mod tests;
