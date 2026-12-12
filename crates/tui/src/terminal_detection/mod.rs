// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Which terminal the interface runs in, from its environment (Codex's
//! `codex-terminal-detection`, the identity only): a heuristic over the
//! variables terminals set. The rewrite's row cap and whether a web link's
//! address can be hidden read it.
//!
//! Over SSH, where the environment describes the remote shell and not the
//! terminal on the other end, the one decision that depends on which
//! terminal that is ([`crate::transcript_mode`]) asks the terminal itself,
//! once, at launch ([`probe_apple_terminal_over_ssh`], Codex's
//! `terminal_probe::terminal_identity`): its primary and secondary device
//! attributes, and whether they are Terminal.app's.

#[cfg(unix)]
mod identity;

/// The terminal applications told apart.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TerminalName {
    AppleTerminal,
    Ghostty,
    Rex,
    Iterm2,
    WarpTerminal,
    VsCode,
    WezTerm,
    Kitty,
    Alacritty,
    Konsole,
    GnomeTerminal,
    Vte,
    WindowsTerminal,
    Dumb,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Multiplexer {
    Tmux,
    Zellij,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TerminalInfo {
    pub(crate) name: TerminalName,
    pub(crate) multiplexer: Option<Multiplexer>,
    /// `TERM`, when set and not blank.
    pub(crate) term: Option<String>,
}

pub(crate) fn forwards_copy_shortcut(terminal: &TerminalInfo, version: Option<&str>) -> bool {
    terminal.multiplexer.is_none()
        && match terminal.name {
            TerminalName::Ghostty => version
                .and_then(|v| semver::Version::parse(v).ok())
                .is_some_and(|v| v >= semver::Version::new(1, 2, 0)),
            TerminalName::WindowsTerminal => true,
            TerminalName::Kitty => cfg!(target_os = "macos"),
            TerminalName::VsCode => cfg!(windows),
            _ => false,
        }
}

/// The terminal of this process's environment.
pub(crate) fn terminal_info() -> TerminalInfo {
    detect(|name| std::env::var(name).ok())
}

/// The terminal `var` describes; `var` returns a variable that is set,
/// even empty. Explicit identifiers come first, then terminal-specific
/// variables, then `TERM`: `TERM_PROGRAM` (but tmux's) masks the later
/// probes, as in Codex.
pub(crate) fn detect(var: impl Fn(&str) -> Option<String>) -> TerminalInfo {
    let has = |name: &str| var(name).is_some();
    let non_empty = |name: &str| var(name).filter(|value| !value.trim().is_empty());
    let term = non_empty("TERM");
    let info = |name| TerminalInfo {
        name,
        multiplexer: multiplexer(&non_empty),
        term: term.clone(),
    };

    if let Some(program) = non_empty("TERM_PROGRAM").filter(|p| !p.eq_ignore_ascii_case("tmux")) {
        return info(name_from_term_program(&program));
    }
    if non_empty("GHOSTTY_RESOURCES_DIR").is_some() {
        return info(TerminalName::Ghostty);
    }
    if has("WEZTERM_VERSION") {
        return info(TerminalName::WezTerm);
    }
    if has("ITERM_SESSION_ID") || has("ITERM_PROFILE") || has("ITERM_PROFILE_NAME") {
        return info(TerminalName::Iterm2);
    }
    let raw_term = var("TERM").unwrap_or_default();
    if has("KITTY_WINDOW_ID") || raw_term.contains("kitty") {
        return info(TerminalName::Kitty);
    }
    if has("ALACRITTY_SOCKET") || raw_term == "alacritty" {
        return info(TerminalName::Alacritty);
    }
    if has("KONSOLE_VERSION") {
        return info(TerminalName::Konsole);
    }
    if has("GNOME_TERMINAL_SCREEN") {
        return info(TerminalName::GnomeTerminal);
    }
    if has("VTE_VERSION") {
        return info(TerminalName::Vte);
    }
    if has("WT_SESSION") {
        return info(TerminalName::WindowsTerminal);
    }
    let name = match term.as_deref() {
        Some("dumb") => TerminalName::Dumb,
        Some("xterm-ghostty") => TerminalName::Ghostty,
        Some("xterm-rex") => TerminalName::Rex,
        Some("wezterm" | "wezterm-mux") => TerminalName::WezTerm,
        _ => TerminalName::Unknown,
    };
    info(name)
}

fn multiplexer(non_empty: &impl Fn(&str) -> Option<String>) -> Option<Multiplexer> {
    if non_empty("TMUX").is_some() || non_empty("TMUX_PANE").is_some() {
        return Some(Multiplexer::Tmux);
    }
    ["ZELLIJ", "ZELLIJ_SESSION_NAME", "ZELLIJ_VERSION"]
        .iter()
        .any(|name| non_empty(name).is_some())
        .then_some(Multiplexer::Zellij)
}

fn name_from_term_program(value: &str) -> TerminalName {
    let normalized: String = value
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_' | '.'))
        .map(|c| c.to_ascii_lowercase())
        .collect();

    match normalized.as_str() {
        "appleterminal" => TerminalName::AppleTerminal,
        "ghostty" => TerminalName::Ghostty,
        "rex" => TerminalName::Rex,
        "iterm" | "iterm2" | "itermapp" => TerminalName::Iterm2,
        "warp" | "warpterminal" => TerminalName::WarpTerminal,
        "vscode" => TerminalName::VsCode,
        "wezterm" => TerminalName::WezTerm,
        "kitty" => TerminalName::Kitty,
        "alacritty" => TerminalName::Alacritty,
        "konsole" => TerminalName::Konsole,
        "gnometerminal" => TerminalName::GnomeTerminal,
        "vte" => TerminalName::Vte,
        "windowsterminal" => TerminalName::WindowsTerminal,
        "dumb" => TerminalName::Dumb,
        _ => TerminalName::Unknown,
    }
}

#[cfg(test)]
mod tests;

/// Asks the terminal whether it is Terminal.app, in an SSH session without
/// a multiplexer; `None` when there is nothing to ask or it does not say.
///
/// Terminal.app over SSH is the one terminal whose alternate screen loses
/// the scrollback the interface writes on leaving it, which is why `auto`
/// keeps the transcript off it there; every other terminal over SSH takes
/// the alternate screen as it does locally. The reply is read with a
/// deadline while the ordinary input reader is paused. Any interleaved
/// keystrokes go to the same queue as ordinary input.
#[cfg(unix)]
pub(crate) fn probe_apple_terminal_over_ssh(
    sender: &crate::app_event::AppEventSender,
    pause: impl FnOnce(),
) -> Option<bool> {
    if terminal_info().multiplexer.is_some() || !crate::transcript_mode::is_ssh_session() {
        return None;
    }
    pause();
    identity::probe(sender)
}

/// Windows has no Terminal.app to recognize, and the console reports its
/// own attributes; nothing is asked.
#[cfg(not(unix))]
pub(crate) fn probe_apple_terminal_over_ssh(
    _sender: &crate::app_event::AppEventSender,
    _pause: impl FnOnce(),
) -> Option<bool> {
    None
}
