use super::*;
use crate::{commands::directory, pager_overlay::Overlay, plugins::trajectory};
use hanafubuki_agent_ui_host::UiHost;

impl Harness {
    fn with_trajectory(&mut self, run: impl FnOnce(&mut Self)) {
        let host = Arc::new(
            self._model_runtime
                .block_on(UiHost::start(
                    directory::builtin_plugin(),
                    vec![trajectory::plugin()],
                    false,
                ))
                .unwrap(),
        );
        let _installed = directory::install(host.clone());
        run(self);
        self._model_runtime
            .block_on(host.shutdown(Instant::now() + DEADLINE))
            .unwrap();
    }
}

#[test]
fn trajectory_opens_in_both_modes_without_creating_a_session_or_replaying_a_turn() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        Harness::start_with(vec![assistant_events("answer shown")], true, mode).with_trajectory(
            |h| {
                h.type_and_submit("/trajectory");
                h.pump_until_screen_shows("Start or resume a conversation");
                assert!(h.app.bridge.session_id().is_none());
                h.type_and_submit("request to inspect");
                h.pump_until_screen_shows("answer shown");
                h.pump_until_turn_ends();
                h.type_and_submit("/trajectory");
                let screen = h.pump_until_screen_shows("Step 1");
                assert!(
                    screen.contains("Trajectory") && screen.contains("request to inspect"),
                    "{screen}"
                );
                h.key(KeyCode::Up);
                h.key(KeyCode::Enter);
                h.pump_until_screen_shows("Overview");
                h.key(KeyCode::Esc);
                assert!(matches!(h.app.overlay, Some(Overlay::Trajectory(_))));
                h.key(KeyCode::Esc);
                assert!(h.app.overlay.is_none());
                h.pump_until_screen_shows("answer shown");
                assert_eq!(h.server.requests().len(), 1);
            },
        );
    }
}

#[test]
fn trajectory_yields_to_approval_and_returns_to_live_work() {
    let mut body = hanafubuki_agent::test_support::HOLD.as_bytes().to_vec();
    body.extend(command_call("echo trajectory-approval"));
    Harness::owned(vec![body, assistant_events("approved and done")]).with_trajectory(|h| {
        h.type_and_submit("run this command");
        h.pump_until("the held request", |h| !h.server.requests().is_empty());
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Trajectory");
        h.server.hold.notify_one();
        h.pump_until_screen_shows("Yes, proceed");
        assert!(h.app.paused_trajectory.is_some());
        h.key(KeyCode::Char('y'));
        h.pump_until_screen_shows("Trajectory");
        h.pump_until_screen_shows("approved and done");
        assert!(h.app.paused_trajectory.is_none());
        h.key(KeyCode::Esc);
        h.pump_until_turn_ends();
        assert_eq!(h.server.requests().len(), 2);
    });
}

#[test]
fn trajectory_search_reveals_a_hidden_reply_and_its_detail_survives_resizing() {
    let text = format!("visible prefix {} find-here", "body ".repeat(40));
    Harness::owned(vec![assistant_events(&text)]).with_trajectory(|h| {
        h.type_and_submit("inspect my request");
        h.pump_until_screen_shows("visible prefix");
        h.pump_until_turn_ends();
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Turn 1");
        h.click_on("Turn 1");
        assert!(!h.screen().contains("visible prefix"), "{}", h.screen());
        h.key(KeyCode::Char('/'));
        h.send(AppEvent::Paste("find-here".into()));
        h.key(KeyCode::Enter);
        let found = h.pump_until_screen_shows("1 match");
        assert!(
            found.contains("visible prefix") && found.matches("find-here").count() == 1,
            "{found}"
        );
        h.key(KeyCode::Enter);
        h.pump_until_screen_shows("Overview");
        h.key(KeyCode::Tab);
        h.tui.terminal.backend_mut().resize(44, HEIGHT);
        h.pump_until("a loaded detail", |h| {
            h.screen().contains("Output") && !h.screen().contains("Loading detail")
        });
        let detail = h.screen();
        assert!(
            detail.contains("Output")
                && detail.contains("visible prefix")
                && !detail.contains("Turn 1"),
            "{detail}"
        );
        h.key(KeyCode::Char('?'));
        h.pump_until_screen_shows("Trajectory shortcuts");
        h.send(AppEvent::Paste("do not paste into chat".into()));
        h.key(KeyCode::Esc);
        h.pump_until_screen_shows("Output");
        h.key(KeyCode::Esc);
        h.pump_until_screen_shows("visible prefix");
        h.key(KeyCode::Esc);
        assert!(matches!(h.app.overlay, Some(Overlay::Trajectory(_))));
        h.tui.terminal.backend_mut().resize(WIDTH, HEIGHT);
        h.pump_until_screen_shows("Compaction");
        h.click_on("Context");
        let screen = h.pump_until_screen_shows("Session total");
        assert!(
            screen.contains("Reported") && screen.contains("Estimated"),
            "{screen}"
        );
        h.key(KeyCode::Tab);
        h.pump_until_screen_shows("No compactions recorded");
        h.key(KeyCode::Esc);
        assert!(h.app.overlay.is_none());
        assert_eq!(h.server.requests().len(), 1);
    });
}

#[test]
fn trajectory_help_owns_escape_and_late_replies_cannot_reopen_a_closed_view() {
    let mut body = hanafubuki_agent::test_support::HOLD.as_bytes().to_vec();
    body.extend(assistant_events("still working after help"));
    Harness::owned(vec![body]).with_trajectory(|h| {
        h.type_and_submit("in progress");
        h.pump_until("a held request", |h| !h.server.requests().is_empty());
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Timeline");
        h.key(KeyCode::Char('?'));
        h.pump_until_screen_shows("Trajectory shortcuts");
        insta::assert_snapshot!("trajectory_shortcuts", h.rows().join("\n"));
        h.key(KeyCode::Esc);
        h.pump_until_screen_shows("in progress");
        assert!(matches!(h.app.overlay, Some(Overlay::Trajectory(_))));
        h.key(KeyCode::Enter);
        h.key(KeyCode::Esc);
        h.key(KeyCode::Esc);
        assert!(h.app.overlay.is_none());
        h.server.hold.notify_one();
        h.pump_until_screen_shows("still working after help");
        assert!(h.app.overlay.is_none());
        h.pump_until_turn_ends();
    });
}
