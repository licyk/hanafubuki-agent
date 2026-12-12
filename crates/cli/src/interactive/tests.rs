use super::resume_hint;
use hanafubuki_agent::AgentSessionId;
use std::path::Path;

#[test]
fn relaunch_preserves_the_installation_and_only_applies_session_options_to_a_new_chat() {
    use crate::cli::{Cli, Command, PermissionMode};
    use clap::Parser;

    let first = Cli::try_parse_from([
        "agent",
        "--data-dir",
        "custom home",
        "-C",
        "my project",
        "--add-dir",
        "shared files",
        "--no-alt-screen",
        "--profile",
        "work",
        "-c",
        "memory.enabled=true",
        "--model",
        "original",
        "--role",
        "reviewer",
        "--permission-mode",
        "full-access",
        "--instructions-file",
        "first.md",
        "do not submit twice",
    ])
    .unwrap();
    let relaunch = |session| {
        let command = super::relaunch_command(Path::new("new cli"), &first.global, session);
        let cli =
            Cli::try_parse_from(std::iter::once(command.get_program()).chain(command.get_args()))
                .unwrap();
        assert!(cli.prompt.is_none());
        assert_eq!(cli.global.data_dir, first.global.data_dir);
        assert_eq!(cli.global.cd, first.global.cd);
        assert_eq!(cli.global.add_dirs, first.global.add_dirs);
        assert_eq!(cli.global.profile, first.global.profile);
        assert_eq!(cli.global.overrides, first.global.overrides);
        assert!(cli.global.no_alt_screen);
        cli
    };
    let continued = relaunch(Some(AgentSessionId::new(52)));
    assert!(matches!(continued.command,
        Some(Command::Resume {session: Some(id), prompt: None, last: false}) if id == "52"));
    assert!(continued.global.permission_mode.is_none());
    assert!(continued.global.instructions_file.is_none());
    assert!(continued.global.model.is_none());
    assert!(continued.global.role.is_none());

    let fresh = relaunch(None);
    assert!(fresh.command.is_none());
    assert_eq!(
        fresh.global.permission_mode,
        Some(PermissionMode::FullAccess)
    );
    assert_eq!(
        fresh.global.instructions_file,
        first.global.instructions_file
    );
    assert_eq!(fresh.global.model, first.global.model);
    assert_eq!(fresh.global.role, first.global.role);
}

#[test]
fn exiting_without_a_session_has_no_resume_command() {
    assert_eq!(resume_hint(None, Some(Path::new("custom home"))), None);
}

#[test]
fn a_session_has_a_direct_resume_command() {
    assert_eq!(
        resume_hint(Some(AgentSessionId::new(52)), None).as_deref(),
        Some("To continue this session, run:\n  hanafubuki-agent resume 52")
    );
}

#[cfg(unix)]
#[test]
fn a_custom_data_directory_is_one_literal_shell_argument() {
    use clap::Parser;

    let directory = "/tmp/Agent's home/$HOME `echo unexpected`";
    let hint = resume_hint(Some(AgentSessionId::new(52)), Some(Path::new(directory))).unwrap();
    let command = hint.lines().nth(1).unwrap();
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("set -- {command}; printf '%s\\0' \"$@\""))
        .output()
        .unwrap();
    assert!(output.status.success());
    let arguments = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|arg| !arg.is_empty())
        .map(|arg| std::str::from_utf8(arg).unwrap());
    let cli = crate::cli::Cli::try_parse_from(arguments).unwrap();
    assert_eq!(cli.global.data_dir.as_deref(), Some(Path::new(directory)));
    assert!(
        matches!(cli.command, Some(crate::cli::Command::Resume { session: Some(id), .. }) if id == "52")
    );
}

#[cfg(windows)]
#[test]
fn a_custom_data_directory_is_quoted_for_powershell() {
    assert_eq!(
        resume_hint(Some(AgentSessionId::new(52)), Some(Path::new("C:\\Agent's home\\$data"))).as_deref(),
        Some("To continue this session, run:\n  hanafubuki-agent resume 52 --data-dir 'C:\\Agent''s home\\$data'")
    );
}
