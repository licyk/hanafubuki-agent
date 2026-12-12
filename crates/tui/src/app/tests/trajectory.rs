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
