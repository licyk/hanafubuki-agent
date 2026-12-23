use super::*;

#[test]
fn cold_start_reaches_the_model_once_and_diagnostics_contain_only_timings() {
    let installed = Installed::new();
    let timings = installed.root.path().join("startup.txt");
    std::fs::File::create(&timings).unwrap();
    let mut term = installed.launch(
        Path::new(BINARY),
        &["The private launch prompt"],
        &[(
            "HANAFUBUKI_AGENT_STARTUP_TIMINGS",
            timings.to_str().unwrap(),
        )],
    );
    term.wait_for("Done.");
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0, "{}", term.contents());
    assert_eq!(installed.model.requests().len(), 1);

    let text = std::fs::read_to_string(&timings).unwrap();
    let stages = text
        .lines()
        .map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next().unwrap().parse::<u32>().unwrap();
            let micros = fields.next().unwrap().parse::<u64>().unwrap();
            let stage = fields.next().unwrap();
            assert!(fields.next().is_none(), "{line}");
            (pid, micros, stage)
        })
        .collect::<Vec<_>>();
    let ordered = |names: &[&str]| {
        let mut stream = stages.iter();
        let mut pid = None;
        let mut previous = 0;
        for name in names {
            let &(process, micros, _) = stream
                .find(|(_, _, stage)| stage == name)
                .unwrap_or_else(|| panic!("missing {name} in {text}"));
            assert_eq!(*pid.get_or_insert(process), process);
            assert!(micros >= previous, "{text}");
            previous = micros;
        }
        pid.unwrap()
    };
    let cli = ordered(&[
        "configuration",
        "update",
        "spawn",
        "instance",
        "subscribed",
        "preferences_ready",
        "viewport",
        "viewport_ready",
        "submit_ready",
        "admission",
    ]);
    let daemon = ordered(&[
        "construct",
        "history_open",
        "history_ready",
        "recover",
        "plugins_ready",
        "listening",
    ]);
    assert_ne!(cli, daemon);
    assert!(!text.contains("private") && !text.contains("fixture-model"));
    assert!(!term.written().contains("history_open"));
}

#[test]
fn neither_mode_queries_the_cursor_and_neither_waits_on_keyboard_support() {
    for mode in ["always", "never"] {
        let installed = Installed::new();
        let mut term = installed.launch(
            Path::new(BINARY),
            &["-c", &format!("tui.alternateScreen={mode}")],
            &[],
        );
        term.wait_for(INTERFACE);
        term.submit("/quit");
        assert_eq!(term.exit_code(), 0);
        let bytes = term.written();
        assert!(
            !bytes.contains("\x1b[6n"),
            "{mode}: no cursor query is sent"
        );
        assert!(!bytes.contains("\x1b[?u"));
        assert!(bytes.contains("\x1b[>7u"));
        assert!(bytes.contains("\x1b[<1u"));
    }
}

#[test]
fn ssh_and_inline_position_replies_keep_the_interleaved_draft() {
    let installed = Installed::new();
    let mut term = installed.launch(
        Path::new(BINARY),
        &["-c", "tui.alternateScreen=auto"],
        &[("SSH_CONNECTION", "probe-input")],
    );
    term.wait_for(INTERFACE);
    let bytes = term.written();
    assert!(bytes.contains("\x1b[>c") && !bytes.contains("\x1b[6n"));
    term.wait_for("尾输入");
    // An empty bracketed paste requests a clipboard image. The draft
    // already arrived with paste delimiters, so press just Enter here.
    term.send("\r");
    term.wait_for("Done.");
    let requests = installed.model.requests();
    assert_eq!(requests.len(), 1);
    let expected = format!("中文{}尾输入", "界".repeat(96));
    assert!(String::from_utf8_lossy(&requests[0].body).contains(&expected));
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
}

#[test]
fn a_non_apple_ssh_terminal_does_not_insert_the_second_reply_in_the_first_command() {
    let installed = Installed::new();
    let mut term = installed.launch(
        Path::new(BINARY),
        &["-c", "tui.alternateScreen=auto"],
        &[("SSH_CONNECTION", "remote")],
    );
    term.wait_for(INTERFACE);
    assert!(term.written().contains("\x1b[>c"));
    assert!(!term.contents().contains("0;1;0c"));
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
    assert!(installed.model.requests().is_empty());
}

#[test]
fn closing_a_launcher_during_recovery_leaves_one_boot_for_the_next_terminal() {
    let installed = Installed::new();
    let timings = installed.root.path().join("startup.txt");
    std::fs::File::create(&timings).unwrap();
    let env = [(
        "HANAFUBUKI_AGENT_STARTUP_TIMINGS",
        timings.to_str().unwrap(),
    )];
    let history = installed.home().join("history");
    std::fs::create_dir_all(&history).unwrap();
    let lock = std::fs::File::create(history.join(".startup.lock")).unwrap();
    lock.lock().unwrap();
    let count = |stage: &str| {
        std::fs::read_to_string(&timings)
            .unwrap()
            .lines()
            .filter(|line| line.split_whitespace().last() == Some(stage))
            .count()
    };
    let mut first = installed.launch(Path::new(BINARY), &[], &env);
    first.wait_for_screen("the detached daemon waiting for history", |_| {
        count("history_open") == 1
    });
    first.send("\x03");
    assert_eq!(first.exit_code(), 0);
    let mut second = installed.launch(Path::new(BINARY), &[], &env);
    second.wait_for_screen("the second launcher waiting for the same instance", |_| {
        count("launch_lock_wait") == 2
    });
    second.send("draft");
    second.wait_for("draft");
    assert_eq!(count("listening"), 0);
    drop(lock);
    second.wait_for(INTERFACE);
    second.wait_for("draft");
    second.send("\x15");
    second.submit("/quit");
    assert_eq!(second.exit_code(), 0);
    for stage in ["spawn", "history_open", "recover", "listening"] {
        assert_eq!(count(stage), 1, "{stage}");
    }
    assert!(installed.model.requests().is_empty());
}

fn hold_launch(installed: &Installed) -> std::fs::File {
    let dirs = hanafubuki_agent::AgentDirs::resolve(Some(installed.home())).unwrap();
    hanafubuki_agent_local_socket::prepare_shared_daemon_socket_directory().unwrap();
    let socket = hanafubuki_agent_app_server::transport::socket::instance_socket_path(
        &dirs.instance_id().unwrap(),
    )
    .unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(socket.with_extension("start.lock"))
        .unwrap();
    lock.lock().unwrap();
    lock
}

#[test]
fn while_another_launcher_owns_the_lock_the_editor_can_cancel_without_starting_a_server() {
    let installed = Installed::new();
    let _blocked = hold_launch(&installed);
    let mut term = installed.launch(Path::new(BINARY), &[], &[]);
    term.wait_for("Starting local daemon");
    term.send("\x1b[200~中稿\x1b[201~\x1b[D文\r");
    term.wait_for("中文稿");
    term.send("\x03");
    assert_eq!(term.exit_code(), 0);
    assert!(!installed.agent_started());
    assert!(installed.model.requests().is_empty());
    let bytes = term.written();
    assert!(bytes.contains("\x1b[?2004l") && bytes.contains("\x1b[<1u"));
    assert!(!bytes.contains("\x1b[?1049h"));
}

#[test]
fn resizing_a_pane_does_not_leave_the_next_key_waiting_for_another_key() {
    let installed = Installed::new();
    let blocked = hold_launch(&installed);
    let mut term = installed.launch(Path::new(BINARY), &[], &[("TMUX", "test")]);
    term.wait_for("Starting");
    let draft = "中文 abcdefghijklmnopqrstuvwxyz";
    term.send(&format!("\x1b[200~{draft}\x1b[201~"));
    term.wait_for("uvwxyz");
    term.master
        .resize(PtySize {
            rows: ROWS,
            cols: COLUMNS / 2,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    term.send("Z");
    term.wait_for("uvwxyzZ");
    drop(blocked);
    term.wait_for(INTERFACE);
    term.wait_for(&format!("{draft}Z"));
    term.send("\x15");
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
    assert!(installed.model.requests().is_empty());
}

#[test]
fn early_enter_before_keymap_does_not_send_and_cli_prompt_precedes_the_draft() {
    for arguments in [&[][..], &["Prompt from CLI"][..]] {
        let installed = Installed::new();
        let blocked = hold_launch(&installed);
        let mut term = installed.launch(Path::new(BINARY), arguments, &[]);
        term.wait_for("Starting local daemon");
        term.submit("private draft");
        term.wait_for("private draft");
        assert!(installed.model.requests().is_empty());
        drop(blocked);
        if arguments.is_empty() {
            term.wait_for(INTERFACE);
        } else {
            term.wait_for("Done.");
        }
        term.wait_for("private draft");
        term.send("\x15");
        term.submit("/quit");
        assert_eq!(term.exit_code(), 0);
        let requests = installed.model.requests();
        assert_eq!(requests.len(), arguments.len());
        if let Some(request) = requests.first() {
            let body = String::from_utf8_lossy(&request.body);
            assert!(body.contains("Prompt from CLI") && !body.contains("private draft"));
        }
    }
}

#[test]
fn a_multiplexer_over_ssh_skips_device_identification() {
    let installed = Installed::new();
    let mut term = installed.launch(
        Path::new(BINARY),
        &[],
        &[("SSH_CONNECTION", "probe-input"), ("TMUX", "test")],
    );
    term.wait_for(INTERFACE);
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
    assert!(!term.written().contains("\x1b[>c"));
}

#[test]
fn setup_keeps_an_early_enter_out_of_the_picker_and_the_cli_prompt_out_of_the_draft() {
    let installed = Installed::new();
    std::fs::remove_file(installed.home().join("providers.toml")).unwrap();
    let blocked = hold_launch(&installed);
    let mut term = installed.launch(Path::new(BINARY), &["from the CLI"], &[]);
    term.wait_for("Starting local daemon");
    term.submit("private draft");
    term.wait_for("private draft");
    drop(blocked);
    term.wait_for("Add a Provider");
    term.send("\x1b");
    term.wait_for("General");
    term.send("\x1b");
    term.wait_for("from the CLI");
    assert!(!term.contents().contains("private draft"));
    term.send("\x12pri");
    term.wait_for("private draft");
    term.send("\x1b");
    term.wait_for("from the CLI");
    term.send("\x15");
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
    assert!(installed.model.requests().is_empty());
}
