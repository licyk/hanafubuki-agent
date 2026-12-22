use super::*;

#[test]
fn trajectory_uses_the_live_daemon_and_persisted_requests_in_both_terminal_modes() {
    let installed = Installed::new();
    for scrollback in [false, true] {
        let mut args = vec![
            "-c",
            "tui.alternateScreen=always",
            "Inspect this trajectory",
        ];
        if scrollback {
            args.insert(0, "--no-alt-screen");
        }
        let mut term = installed.launch(Path::new(BINARY), &args, &[]);
        term.wait_for_screen("the completed response", |screen| {
            screen.contains("Done.") && !screen.contains("esc to interrupt")
        });
        let requests = installed.model.requests().len();
        term.submit("/trajectory");
        term.wait_for("Step 1");
        term.send("?");
        term.wait_for("Trajectory shortcuts");
        term.send("\x1b");
        // Help also has a "Timeline & pointer" heading. Sending m before
        // Esc has been processed can turn the two keys into Alt+m.
        term.wait_for_screen("the timeline after closing help", |screen| {
            screen.contains("Timeline") && !screen.contains("Trajectory shortcuts")
        });
        term.send("m");
        term.wait_for("Clock");
        term.send("+");
        term.wait_for("Zoomed");
        term.send("0");
        term.send("\t");
        // Context opens as a list filling the body; Enter opens the inspector.
        term.wait_for("≈ estimate");
        term.send("\r");
        term.wait_for("Session total");
        term.send("\x1b");
        term.wait_for_screen("the context view after leaving detail", |s| {
            s.contains("≈ estimate") && !s.contains("Session total")
        });
        term.close_to_composer("≈ estimate");
        assert_eq!(installed.model.requests().len(), requests);
        term.submit("/quit");
        assert_eq!(term.exit_code(), 0, "{}", term.contents());

        let mut restored = installed.launch(
            Path::new(BINARY),
            &["-c", "tui.alternateScreen=always", "resume", "--last"],
            &[],
        );
        restored.wait_for("Done.");
        restored.submit("/trajectory:open");
        restored.wait_for("Step 1");
        restored.send("/");
        restored.wait_for("Find  ");
        restored.submit("Inspect this trajectory");
        restored.wait_for("1 match");
        restored.send("\x1b");
        restored.wait_for_screen("the trajectory after cancelling search", |screen| {
            screen.contains("Timeline") && !screen.contains("1 match")
        });
        restored.close_to_composer("Timeline");
        restored.submit("/quit");
        assert_eq!(restored.exit_code(), 0, "{}", restored.contents());
        assert_eq!(installed.model.requests().len(), requests);
    }
}
