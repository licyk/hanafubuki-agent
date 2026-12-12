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

#[test]
fn shell_patch_runs_in_the_servers_workdir_under_patch_approval() {
    #[cfg(windows)]
    if hanafubuki_agent_local_socket::ensure_daemon_launcher().is_err() {
        return;
    }
    let args = serde_json::json!({"cmd":"cd 'inner dir' && applypatch <<'END'\n*** Begin Patch\n*** Add File: result\n+done\n*** End Patch\nEND","workdir":"outer"});
    let model = Model::start(vec![
        tool_events("exec_command", &args.to_string()),
        assistant_events("Denied."),
        tool_events("exec_command", &args.to_string()),
        assistant_events("Applied."),
    ]);
    let home = Home::new().with_provider(&model.server.base_url);
    std::fs::create_dir_all(home.cwd.join("outer/inner dir")).unwrap();
    home.run(&["daemon", "start"]).expect(0);
    struct Stop<'a>(&'a Home);
    impl Drop for Stop<'_> {
        fn drop(&mut self) {
            self.0.run(&["daemon", "stop"]);
        }
    }
    let _stop = Stop(&home);
    let result = home.cwd.join("outer/inner dir/result");
    let client = tempfile::tempdir().unwrap();
    let client_result = client.path().join("outer/inner dir/result");
    std::fs::create_dir_all(client_result.parent().unwrap()).unwrap();
    std::fs::write(&client_result, "client copy").unwrap();
    let run = |approve: &str| {
        support::Run(
            home.command()
                .current_dir(client.path())
                .arg("--cd")
                .arg(&home.cwd)
                .args(["exec", "--json", "--approve", approve, "Patch the file."])
                .output()
                .unwrap(),
        )
        .expect(0)
    };

    let denied = run("allow:exec_command");
    assert!(
        denied.stderr().contains("approval denied: apply_patch"),
        "{} {}",
        denied.stderr(),
        denied.stdout()
    );
    assert!(!result.exists());
    let granted = run("allow:apply_patch");
    assert!(
        granted.stderr().contains("approval allowed: apply_patch"),
        "{} {}",
        granted.stderr(),
        granted.stdout()
    );
    assert_eq!(std::fs::read(result).unwrap(), b"done\n");
    assert!(!home.cwd.join("result").exists());
    assert_eq!(std::fs::read(client_result).unwrap(), b"client copy");
}

#[test]
fn force_restart_interrupts_an_in_flight_turn_and_serves_again() {
    #[cfg(windows)]
    if hanafubuki_agent_local_socket::ensure_daemon_launcher().is_err() {
        return;
    }
    let model = Model::start(vec![
        [HOLD.as_bytes(), &assistant_events("Old reply.")].concat(),
        assistant_events("New daemon ready."),
    ]);
    let home = Home::new().with_provider(&model.server.base_url);
    home.run(&["daemon", "start"]).expect(0);
    let previous = home.run(&["daemon", "status"]).expect(0).stdout();
    let mut turn = home
        .command()
        .args(["exec", "Wait."])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while model.request_count() == 0 {
        assert!(turn.try_wait().unwrap().is_none());
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(25));
    }
    let mut restart = home
        .command()
        .args(["daemon", "restart", "--force"])
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(45);
    while restart.try_wait().unwrap().is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    let restarted = restart.try_wait().unwrap();
    model.server.hold.notify_one();
    let interrupted = turn.wait().unwrap();
    let current = home.run(&["daemon", "status"]);
    let next = home.run(&["exec", "Continue."]);
    home.run(&["daemon", "stop"]).expect(0);
    assert!(restarted
        .expect("restart waited for model output")
        .success());
    assert!(!interrupted.success());
    assert_ne!(previous, current.expect(0).stdout());
    assert!(next.expect(0).stdout().contains("New daemon ready."));
}
