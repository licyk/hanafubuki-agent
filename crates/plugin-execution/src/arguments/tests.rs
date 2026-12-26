use hanafubuki_agent_contracts::tools::arguments::ArgumentNotes;
use hanafubuki_agent_contracts::ToolCallValidationError;
use serde_json::{json, Value};

use super::{parse as parse_with_timeout, ExecCall};
use crate::tool::ExecToolKind;

/// The plugin's command timeout in these tests.
const COMMAND_TIMEOUT_MS: u64 = 7 * 60_000;

/// Every shell name the schema offers parses, and each keeps its own identity:
/// `bash` is not `posix`, and `powershell` is not `power_shell`.
#[test]
fn every_named_shell_parses_as_itself() {
    use hanafubuki_agent_execution::PlatformShell;

    for (name, expected) in [
        ("posix", PlatformShell::Posix),
        ("bash", PlatformShell::Bash),
        ("sh", PlatformShell::Sh),
        ("power_shell", PlatformShell::PowerShell),
        ("pwsh", PlatformShell::Pwsh),
        ("powershell", PlatformShell::WindowsPowerShell),
        ("cmd", PlatformShell::Cmd),
    ] {
        let (ExecCall::ExecCommand(request), _) = parse(
            ExecToolKind::ExecCommand,
            &json!({ "cmd": "echo hi", "shell": name }),
        )
        .unwrap() else {
            panic!("exec_command parses to a command");
        };
        assert_eq!(request.shell, Some(expected), "{name}");
    }
}

#[test]
fn login_preserves_explicit_values_and_shell_defaults() {
    for (argument, expected) in [
        (json!({}), None),
        (json!({ "login": null }), None),
        (json!({ "login": true }), Some(true)),
        (json!({ "login": false }), Some(false)),
    ] {
        for shell in [
            json!(null),
            json!("posix"),
            json!("power_shell"),
            json!("cmd"),
        ] {
            let mut raw = argument.clone();
            raw["cmd"] = json!("echo test");
            raw["shell"] = shell;
            let (ExecCall::ExecCommand(request), _) =
                parse(ExecToolKind::ExecCommand, &raw).unwrap()
            else {
                panic!("exec_command parses to a command");
            };
            assert_eq!(request.login, expected);
        }
    }
}

fn parse(
    kind: ExecToolKind,
    raw: &Value,
) -> Result<(ExecCall, ArgumentNotes), ToolCallValidationError> {
    parse_with_timeout(kind, raw, COMMAND_TIMEOUT_MS)
}

/// A command's timeout is the plugin's, which no argument sets: a
/// `timeout_ms` the model adds is ignored like any unknown key.
#[test]
fn a_command_runs_for_the_plugins_timeout_whatever_the_arguments_say() {
    for arguments in [
        json!({ "cmd": "sleep 1" }),
        json!({ "cmd": "sleep 1", "timeout_ms": 1, "timeout": 1 }),
    ] {
        let (ExecCall::ExecCommand(request), _) =
            parse_with_timeout(ExecToolKind::ExecCommand, &arguments, 90 * 60_000).unwrap()
        else {
            panic!("exec_command parses to a command");
        };
        assert_eq!(request.timeout_ms, 90 * 60_000, "{arguments}");
    }
}

#[test]
fn execution_tools_are_typed_and_do_not_accept_executor_capabilities() {
    let (ExecCall::ExecCommand(request), _) = parse(
        ExecToolKind::ExecCommand,
        &json!({
            "cmd": "program argument",
            "shell": null,
            "login": null,
            "tty": null,
            "workdir": null,
            "yield_time_ms": 1000,
            "max_output_bytes": 4096
        }),
    )
    .unwrap() else {
        panic!("exec_command parses to a command");
    };
    assert_eq!(request.cmd, "program argument");
    assert_eq!(request.login, None, "login defaults depend on the shell");

    // The executor's capabilities are never arguments: a key that names one
    // is ignored and changes nothing.
    for forbidden in ["argv", "executorId", "receipt", "confirmed"] {
        let arguments = json!({
            "cmd": "program",
            "shell": null,
            "login": null,
            "tty": null,
            "yield_time_ms": null,
            "max_output_bytes": null,
            "workdir": null
        });
        let mut forged = arguments.clone();
        forged[forbidden] = json!("forged");
        assert_eq!(
            parse(ExecToolKind::ExecCommand, &forged).unwrap(),
            parse(ExecToolKind::ExecCommand, &arguments).unwrap()
        );
    }
    for (kind, arguments) in [
        (
            ExecToolKind::WriteStdin,
            json!({ "session_id": 1, "chars": null, "yield_time_ms": null, "max_output_bytes": null }),
        ),
        (
            ExecToolKind::ResizeExecution,
            json!({ "session_id": 1, "cols": 80, "rows": 24 }),
        ),
    ] {
        let mut forged = arguments.clone();
        forged["receipt"] = json!("forged");
        assert_eq!(
            parse(kind, &forged).unwrap(),
            parse(kind, &arguments).unwrap()
        );
    }
    assert!(matches!(
        parse(
            ExecToolKind::ExecCommand,
            &json!({ "cmd": "x", "shell": "fish", "login": null, "tty": null, "yield_time_ms": null, "max_output_bytes": null, "workdir": null })
        ),
        Err(ToolCallValidationError::InvalidArgument("shell"))
    ));
    assert!(matches!(
        parse(ExecToolKind::ExecCommand, &json!({ "shell": null })),
        Err(ToolCallValidationError::MissingArgument("cmd"))
    ));
}

#[test]
fn write_stdin_default_wait_distinguishes_input_from_polling() {
    let wait = |chars: Value| {
        match parse(
        ExecToolKind::WriteStdin,
        &json!({ "session_id": 1, "chars": chars, "yield_time_ms": null, "max_output_bytes": null }),
    )
    .unwrap()
    .0
    {
        ExecCall::WriteStdin { yield_time_ms, .. } => yield_time_ms,
        _ => panic!("write_stdin parses to input"),
    }
    };
    assert_eq!(wait(json!("input")), 250);
    assert_eq!(wait(json!("")), 5_000);
    assert_eq!(wait(Value::Null), 5_000);
}

/// Only `cmd` is required of `exec_command`, as in Codex; every other
/// property is optional so a model need not spell out `null` for each.
#[test]
fn only_cmd_is_required_by_the_exec_command_schema() {
    let (_, schema) = crate::specs::spec(ExecToolKind::ExecCommand);
    assert_eq!(
        schema["required"].as_array().map(|required| required
            .iter()
            .filter_map(|name| name.as_str())
            .collect::<Vec<_>>()),
        Some(vec!["cmd"])
    );
    for optional in [
        "shell",
        "login",
        "tty",
        "yield_time_ms",
        "max_output_bytes",
        "workdir",
        "sandbox_permissions",
        "justification",
    ] {
        assert!(
            schema["properties"].get(optional).is_some(),
            "{optional} stays an optional property"
        );
    }
}

/// As in Codex, `cmd` has no length bound: neither the schema nor the
/// parser caps it.
#[test]
fn an_unbounded_command_parses_like_codex() {
    let (_, schema) = crate::specs::spec(ExecToolKind::ExecCommand);
    assert!(schema["properties"]["cmd"].get("maxLength").is_none());
    let cmd = format!("echo {}", "x".repeat(100 * 1024));
    let (ExecCall::ExecCommand(request), _) =
        parse(ExecToolKind::ExecCommand, &json!({ "cmd": cmd.clone() })).unwrap()
    else {
        panic!("exec_command parses to a command");
    };
    assert_eq!(request.cmd, cmd);
}

/// Only `cmd` is required, as in Codex: an omitted nullable field means the
/// same as `null`, so a call naming nothing else parses to the defaults.
#[test]
fn omitted_nullable_fields_read_as_null() {
    let (minimal, _) = parse(ExecToolKind::ExecCommand, &json!({ "cmd": "program" })).unwrap();
    let (explicit_null, _) = parse(
        ExecToolKind::ExecCommand,
        &json!({
            "cmd": "program",
            "shell": null,
            "login": null,
            "tty": null,
            "yield_time_ms": null,
            "max_output_bytes": null,
            "workdir": null,
            "sandbox_permissions": null,
            "justification": null
        }),
    )
    .unwrap();
    assert_eq!(minimal, explicit_null);

    for (kind, arguments, nullable) in [
        (
            ExecToolKind::ExecCommand,
            json!({ "cmd": "program", "shell": null, "login": null, "tty": null, "yield_time_ms": null, "max_output_bytes": null, "workdir": null }),
            "workdir",
        ),
        (
            ExecToolKind::WriteStdin,
            json!({ "session_id": 1, "chars": null, "yield_time_ms": null, "max_output_bytes": null }),
            "max_output_bytes",
        ),
    ] {
        let complete = parse(kind, &arguments).unwrap();
        let mut missing = arguments;
        missing.as_object_mut().unwrap().remove(nullable);
        assert_eq!(parse(kind, &missing).unwrap(), complete);
    }
}

#[test]
fn out_of_range_waits_and_caps_are_clamped_with_a_note() {
    let (call, notes) = parse(
        ExecToolKind::WriteStdin,
        &json!({ "session_id": 1, "chars": "", "yield_time_ms": 120000, "max_output_bytes": 0 }),
    )
    .unwrap();
    assert_eq!(
        call,
        ExecCall::WriteStdin {
            session_id: 1,
            chars: String::new(),
            yield_time_ms: 30_000,
            max_output_bytes: Some(1),
        }
    );
    assert_eq!(
        notes.notes(),
        [
            "yield_time_ms 120000 is above its maximum; 30000 was used",
            "max_output_bytes 0 is below its minimum; 1 was used",
        ]
    );
    let (call, notes) = parse(
        ExecToolKind::ResizeExecution,
        &json!({ "session_id": 1, "cols": 900, "rows": 24 }),
    )
    .unwrap();
    assert_eq!(
        call,
        ExecCall::Resize {
            session_id: 1,
            cols: 500,
            rows: 24
        }
    );
    assert_eq!(notes.notes().len(), 1);
    assert!(matches!(
        parse(
            ExecToolKind::ResizeExecution,
            &json!({ "session_id": 1, "rows": 24 })
        ),
        Err(ToolCallValidationError::MissingArgument("cols"))
    ));
}

/// Codex's `sandbox_permissions` and `justification`: `require_escalated`
/// asks to leave the sandbox, with the justification if there is one; a
/// justification without an explicit choice is an error the model reads.
#[test]
fn sandbox_permissions_asks_to_leave_the_sandbox_with_a_justification() {
    let escalation = |permissions: Value, justification: Value| {
        let arguments = json!({
            "cmd": "program",
            "shell": null,
            "login": null,
            "tty": null,
            "yield_time_ms": null,
            "max_output_bytes": null,
            "workdir": null,
            "sandbox_permissions": permissions,
            "justification": justification
        });
        parse(ExecToolKind::ExecCommand, &arguments).map(|(call, _)| match call {
            ExecCall::ExecCommand(request) => request.sandbox_escalation,
            _ => panic!("exec_command parses to a command"),
        })
    };
    assert_eq!(escalation(Value::Null, Value::Null).unwrap(), None);
    assert_eq!(
        escalation(json!("use_default"), json!("ignored")).unwrap(),
        None
    );
    assert_eq!(
        escalation(
            json!("require_escalated"),
            json!("Download the dependencies?")
        )
        .unwrap(),
        Some(hanafubuki_agent_approval::SandboxEscalation {
            justification: Some("Download the dependencies?".to_string())
        })
    );
    assert_eq!(
        escalation(json!("require_escalated"), json!(" ")).unwrap(),
        Some(hanafubuki_agent_approval::SandboxEscalation {
            justification: None
        })
    );
    let error = escalation(Value::Null, json!("Download the dependencies?")).unwrap_err();
    assert!(
        error.to_string().starts_with(
            "invalid tool argument justification: it requires an explicit sandbox_permissions"
        ),
        "{error}"
    );
    assert!(matches!(
        escalation(json!("with_additional_permissions"), Value::Null),
        Err(ToolCallValidationError::InvalidArgument(
            "sandbox_permissions"
        ))
    ));
}

/// On Windows, `shell: "posix"` reaches the bash of Git for Windows or
/// MSYS2 when one is installed, and an omitted shell is still PowerShell.
#[cfg(windows)]
#[test]
fn on_windows_posix_is_an_msys_bash_and_the_default_stays_powershell() {
    use hanafubuki_agent_approval::PermissionActionDetails;
    use hanafubuki_agent_execution::test_support::FakeAgentExecutionProcessPort;
    use hanafubuki_agent_execution::AgentExecutionService;

    let service = AgentExecutionService::with_process_port(FakeAgentExecutionProcessPort::shared());
    service.set_workspace_roots(vec![std::env::current_dir().unwrap()]);
    let program = |shell: Value| {
        let (ExecCall::ExecCommand(request), _) = parse(
            ExecToolKind::ExecCommand,
            &json!({ "cmd": "echo hi", "shell": shell }),
        )
        .unwrap() else {
            panic!("exec_command parses to a command");
        };
        service
            .prepare_exec_command_action(&request)
            .map(|action| match action.details() {
                Some(PermissionActionDetails::Command { program, .. }) => {
                    program.to_ascii_lowercase()
                }
                _ => panic!("a shell action names its program"),
            })
    };
    let default = program(Value::Null).unwrap();
    assert!(
        default.ends_with(r"\pwsh.exe") || default.ends_with(r"\powershell.exe"),
        "{default}"
    );
    let git =
        std::path::Path::new(&std::env::var("ProgramFiles").unwrap()).join(r"Git\usr\bin\bash.exe");
    match program(json!("posix")) {
        Ok(posix) => assert!(
            posix.ends_with(r"\usr\bin\bash.exe") || posix.ends_with(r"\usr\bin\sh.exe"),
            "{posix}"
        ),
        Err(error) => {
            assert!(!git.exists(), "{error}");
            assert!(error.to_string().contains("\"power_shell\""), "{error}");
        }
    }
}

/// The named shells run exactly what they name: a `bash` request never lands
/// on an `sh`, and a `powershell` request never lands on a `pwsh`.
#[cfg(windows)]
#[test]
fn on_windows_a_named_shell_never_falls_back_to_the_other() {
    use hanafubuki_agent_approval::PermissionActionDetails;
    use hanafubuki_agent_execution::test_support::FakeAgentExecutionProcessPort;
    use hanafubuki_agent_execution::AgentExecutionService;

    let service = AgentExecutionService::with_process_port(FakeAgentExecutionProcessPort::shared());
    service.set_workspace_roots(vec![std::env::current_dir().unwrap()]);
    let program = |shell: &str| {
        let (ExecCall::ExecCommand(request), _) = parse(
            ExecToolKind::ExecCommand,
            &json!({ "cmd": "echo hi", "shell": shell }),
        )
        .unwrap() else {
            panic!("exec_command parses to a command");
        };
        service
            .prepare_exec_command_action(&request)
            .map(|action| match action.details() {
                Some(PermissionActionDetails::Command { program, .. }) => {
                    program.to_ascii_lowercase()
                }
                _ => panic!("a shell action names its program"),
            })
    };

    for (shell, expected) in [("bash", r"\bash.exe"), ("sh", r"\sh.exe")] {
        match program(shell) {
            Ok(program) => assert!(program.ends_with(expected), "{shell} ran {program}"),
            Err(error) => assert!(
                error.to_string().contains(&format!("{shell}.exe")),
                "{shell}: {error}"
            ),
        }
    }
    match program("pwsh") {
        Ok(program) => assert!(program.ends_with(r"\pwsh.exe"), "{program}"),
        Err(error) => assert!(error.to_string().contains("pwsh"), "{error}"),
    }
    match program("powershell") {
        Ok(program) => assert!(program.ends_with(r"\powershell.exe"), "{program}"),
        Err(error) => assert!(error.to_string().contains("powershell"), "{error}"),
    }
}
