use super::*;

#[test]
fn online_exec_and_history_share_the_daemon_and_apply_approval_policy() {
    #[cfg(windows)]
    if hanafubuki_agent_local_socket::ensure_daemon_launcher().is_err() {
        return;
    }
    let model = Model::start(vec![
        command_call("echo online"),
        assistant_events("Finished online."),
    ]);
    let home = Home::new().with_provider(&model.server.base_url);
    home.run(&["daemon", "start"]).expect(0);
    struct Stop<'a>(&'a Home);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.run(&["daemon", "stop"]);
        }
    }
    let _stop = Stop(&home);
    std::fs::write(
        home.cwd.join("session-rules.txt"),
        "Online workspace specific instructions.",
    )
    .unwrap();
    let run = home
        .run(&[
            "--instructions-file",
            "session-rules.txt",
            "exec",
            "--json",
            "--approve",
            "allow:exec_command",
            "Run it.",
        ])
        .expect(0);
    let events: Vec<Value> = run
        .stdout()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert!(
        events
            .iter()
            .any(|event| event["kind"]["type"] == "approval_requested"),
        "{events:?}"
    );
    assert_eq!(events.last().unwrap()["kind"]["type"], "turn_completed");
    assert!(
        run.stderr().contains("approval allowed: exec_command"),
        "{}",
        run.stderr()
    );
    let id = events.last().unwrap()["sessionId"]
        .as_u64()
        .unwrap()
        .to_string();
    let shown = home.run(&["sessions", "show", &id]).expect(0);
    assert!(shown.stdout().contains("Finished online."));
    home.run(&["sessions", "archive", &id]).expect(0);
    assert!(home
        .run(&["sessions", "list", "--archived"])
        .expect(0)
        .stdout()
        .contains(&id));
    assert_eq!(model.request_count(), 2);
    assert!(String::from_utf8_lossy(&model.server.requests()[0].body)
        .contains("Online workspace specific instructions."));
}
