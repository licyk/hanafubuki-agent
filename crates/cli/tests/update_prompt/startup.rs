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
fn only_inline_mode_queries_the_cursor_and_neither_waits_on_keyboard_support() {
    for (mode, inline) in [("always", false), ("never", true)] {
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
        assert_eq!(bytes.contains("\x1b[6n"), inline);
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
    assert!(bytes.contains("\x1b[>c") && bytes.contains("\x1b[6n"));
    term.wait_for("中文输入");
    term.send("\x15");
    term.submit("/quit");
    assert_eq!(term.exit_code(), 0);
    assert!(installed.model.requests().is_empty());
}
