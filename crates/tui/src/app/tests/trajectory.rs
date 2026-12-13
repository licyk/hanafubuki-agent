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
                h.type_and_submit("/trajectory:open");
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

#[test]
fn trajectory_plot_hover_drag_zoom_and_keys_leave_the_list_and_chat_in_control() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind as Mouse};
    Harness::owned(vec![assistant_events("chart response")]).with_trajectory(|h| {
        h.type_and_submit("show the plot");
        h.pump_until_screen_shows("chart response");
        h.pump_until_turn_ends();
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Step 1");
        let row_for = |lane: &str| {
            let (y, x) = h
                .rows()
                .iter()
                .enumerate()
                .find_map(|(y, line)| {
                    if !line.trim_start().starts_with(lane) {
                        return None;
                    }
                    line.chars().position(|c| c == '━').map(|x| (y, x))
                })
                .unwrap();
            (x as u16, y as u16)
        };
        let input = row_for("Input");
        let model = row_for("Model");
        let send = |h: &mut Harness, kind, (column, row)| {
            h.send(AppEvent::Mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            }))
        };
        send(h, Mouse::Moved, model);
        assert!(
            h.rows()
                .iter()
                .any(|line| line.contains("Order") && line.contains("Step 1")),
            "{}",
            h.screen()
        );
        send(h, Mouse::Down(MouseButton::Left), input);
        send(h, Mouse::Drag(MouseButton::Left), model);
        send(h, Mouse::Up(MouseButton::Left), model);
        assert!(
            h.screen().contains("Range") && h.screen().contains("1 request ·"),
            "{}",
            h.screen()
        );
        h.key(KeyCode::Esc);
        h.pump_until_screen_shows("Order");
        assert!(!h.screen().contains("Range"));
        send(h, Mouse::ScrollUp, model);
        assert!(h.screen().contains("Zoomed"));
        h.key(KeyCode::Char('0'));
        h.key(KeyCode::Char('m'));
        h.pump_until_screen_shows("Clock");
        h.key(KeyCode::Char('m'));
        h.pump_until_screen_shows("Active");
        h.key(KeyCode::Char('v'));
        h.key(KeyCode::Up);
        h.pump_until_screen_shows("Selecting");
        h.key(KeyCode::Char('v'));
        h.pump_until_screen_shows("Range");
        h.key(KeyCode::Esc);
        assert!(matches!(h.app.overlay, Some(Overlay::Trajectory(_))));
        h.key(KeyCode::Esc);
        assert!(h.app.overlay.is_none());
    });
}

#[test]
fn trajectory_drops_the_detail_when_another_client_takes_the_session() {
    Harness::owned(vec![assistant_events("finished here")]).with_trajectory(|h| {
        h.type_and_submit("original turn");
        h.pump_until_screen_shows("finished here");
        h.pump_until_turn_ends();
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Step 1");
        h.key(KeyCode::Enter);
        h.pump_until_screen_shows("Overview");
        let id = h.app.bridge.session_id().unwrap();
        h.send(AppEvent::Trajectory(Box::new(
            trajectory::Event::ControlLost(id),
        )));
        assert!(h.app.overlay.is_none() && h.app.paused_trajectory.is_none());
        h.pump_until_screen_shows("Another client took control");
        assert_eq!(h.server.requests().len(), 1);
    });
}
#[test]
fn trajectory_hides_both_names_on_server_stop_and_returns_after_restart() {
    Harness::owned(vec![assistant_events("kept locally")]).with_trajectory(|h| {
        h.type_and_submit("run once");
        h.pump_until_screen_shows("kept locally");
        h.pump_until_turn_ends();
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Step 1");
        h.key(KeyCode::Char('/'));
        h.send(AppEvent::Trajectory(Box::new(
            trajectory::Event::Availability(false),
        )));
        assert!(h.app.overlay.is_none());
        assert!(directory::lookup("trajectory").is_none());
        assert!(directory::lookup("trajectory:open").is_none());
        h.pump_until_screen_shows("Trajectory is unavailable");
        h.send(AppEvent::Trajectory(Box::new(
            trajectory::Event::Availability(true),
        )));
        assert!(directory::lookup("trajectory:open").is_some());
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Step 1");
        assert_eq!(h.server.requests().len(), 1);
    });
}
#[test]
fn trajectory_previous_request_crosses_a_page_boundary_with_one_key() {
    use hanafubuki_agent::test_support::tool_calls_events;
    let mut responses: Vec<_> = (1..=18)
        .map(|n| tool_calls_events(&[(&format!("tool-{n}"), "skills_list", "{}")]))
        .collect();
    responses.push(assistant_events("all steps finished"));
    Harness::owned(responses).with_trajectory(|h| {
        h.tui.terminal.backend_mut().resize(125, HEIGHT);
        h.type_and_submit("list skills repeatedly");
        h.pump_until_screen_shows("all steps finished");
        h.pump_until_turn_ends();
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("earlier ↑");
        h.key(KeyCode::Tab);
        h.pump_until_screen_shows("Turn 1 · Step 19 · attempt 1");
        for step in (1..19).rev() {
            h.key(KeyCode::Char('['));
            h.pump_until_screen_shows(&format!("Turn 1 · Step {step} · attempt 1"));
        }
        h.key(KeyCode::Char(']'));
        h.pump_until_screen_shows("Turn 1 · Step 2 · attempt 1");
        h.key(KeyCode::Char('g'));
        h.pump_until_screen_shows("skills_list");
        h.key(KeyCode::Enter);
        h.pump_until_screen_shows("tool-1");
        assert_eq!(h.server.requests().len(), 19);
    });
}

fn trajectory_frame(
    h: &mut Harness,
    last: &mut ratatui::buffer::Buffer,
    now: Instant,
    ticking: bool,
) {
    let Some(Overlay::Trajectory(view)) = h.app.overlay.as_mut() else {
        panic!("lost the trajectory overlay");
    };
    let area = last.area;
    assert_eq!(view.prepare_frame(area, now, last), ticking);
    last.reset();
    view.render(area, last);
}

fn cell_position(buffer: &ratatui::buffer::Buffer, label: &str) -> Option<(u16, u16)> {
    let rect = buffer.area;
    let count = label.chars().count() as u16;
    for y in rect.y..rect.bottom() {
        for x in rect.left()..=rect.right().saturating_sub(count) {
            if label
                .chars()
                .enumerate()
                .all(|(i, ch)| buffer[(x + i as u16, y)].symbol().starts_with(ch))
            {
                return Some((x, y));
            }
        }
    }
    None
}

fn trajectory_key(h: &mut Harness, code: KeyCode) {
    let Some(Overlay::Trajectory(view)) = h.app.overlay.as_mut() else {
        panic!("lost the trajectory overlay");
    };
    view.key_event(
        KeyEvent::new(code, KeyModifiers::NONE),
        &mut h.app.clipboard,
    );
}

#[test]
fn trajectory_slides_only_the_inspector_reverses_in_place_and_stops_requesting_frames() {
    use crate::motion::SLIDE_DURATION as slide;
    use ratatui::{buffer::Buffer, layout::Rect};

    Harness::owned(vec![assistant_events("trail")]).with_trajectory(|h| {
        h.type_and_submit("move the inspector");
        h.pump_until_screen_shows("trail");
        h.pump_until_turn_ends();
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Step 1");
        let mut now = Instant::now();
        for width in [91, 92, 93, 158] {
            let mut buf = Buffer::empty(Rect::new(0, 0, width + 2, 24));
            trajectory_frame(h, &mut buf, now, false);
            let chart = cell_position(&buf, "Order").unwrap();
            assert!(cell_position(&buf, "│").is_none());
            trajectory_key(h, KeyCode::Enter);
            trajectory_frame(h, &mut buf, now, true);
            assert!(cell_position(&buf, "Overview").is_none());
            now += slide / 2;
            trajectory_frame(h, &mut buf, now, true);
            let half = cell_position(&buf, "Overview").unwrap();
            assert_eq!(cell_position(&buf, "Order"), Some(chart));
            trajectory_key(h, KeyCode::Esc);
            trajectory_frame(h, &mut buf, now, true);
            assert_eq!(cell_position(&buf, "Overview"), Some(half));
            trajectory_key(h, KeyCode::Enter);
            trajectory_frame(h, &mut buf, now, true);
            assert_eq!(cell_position(&buf, "Overview"), Some(half));
            now += slide;
            trajectory_frame(h, &mut buf, now, false);
            let open = cell_position(&buf, "Overview").unwrap();
            assert!(open.0 < half.0);
            assert_eq!(open.0, if width >= 92 { width / 5 * 2 + 4 } else { 2 });
            assert_eq!(cell_position(&buf, "│").is_some(), width >= 92);
            assert_eq!(cell_position(&buf, "Order"), Some(chart));
            trajectory_key(h, KeyCode::Char('r'));
            trajectory_frame(h, &mut buf, now, false);
            assert_eq!(cell_position(&buf, "Overview"), Some(open));
            trajectory_key(h, KeyCode::Esc);
            trajectory_frame(h, &mut buf, now, true);
            now += slide / 2;
            trajectory_frame(h, &mut buf, now, true);
            assert_eq!(cell_position(&buf, "Overview"), Some(half));
            now += slide;
            trajectory_frame(h, &mut buf, now, false);
            assert!(cell_position(&buf, "Overview").is_none());
            assert!(cell_position(&buf, "│").is_none());
        }

        trajectory_key(h, KeyCode::Tab);
        let mut buf = Buffer::empty(Rect::new(0, 0, 138, 24));
        trajectory_frame(h, &mut buf, now, false);
        let summary = cell_position(&buf, "│").unwrap();
        for key in [KeyCode::Char('d'), KeyCode::Esc] {
            trajectory_key(h, key);
            trajectory_frame(h, &mut buf, now, true);
            now += slide / 2;
            trajectory_frame(h, &mut buf, now, true);
            assert_eq!(cell_position(&buf, "│"), Some(summary));
            now += slide;
            trajectory_frame(h, &mut buf, now, false);
            assert_eq!(cell_position(&buf, "│"), Some(summary));
        }
        trajectory_key(h, KeyCode::Enter);
        trajectory_frame(h, &mut buf, now, true);
        let mut narrow = Buffer::empty(Rect::new(0, 0, 36, 10));
        trajectory_frame(h, &mut narrow, now, false);
        assert_eq!(cell_position(&narrow, "Overview").unwrap().0, 2);
        assert!(cell_position(&narrow, "│").is_none());
        trajectory_frame(h, &mut buf, now, false);
        assert_eq!(cell_position(&buf, "│"), Some(summary));
    });
}

#[test]
fn trajectory_resizes_the_visible_split_and_restores_its_width_after_closing_the_view() {
    use crate::keymap::{self, Keymap};
    use ratatui::crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind as Mouse};

    let track = |h: &Harness| match h.app.overlay.as_ref().unwrap() {
        Overlay::Trajectory(view) => view.divider.region(),
        _ => None,
    };
    let mouse = |h: &mut Harness, kind, column, row| {
        h.send(AppEvent::Mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }))
    };
    let leader = |h: &mut Harness, ch| {
        h.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
        h.key(KeyCode::Char(ch));
        h.app.draw(&mut h.tui).unwrap();
    };
    Harness::owned(vec![assistant_events("width result")]).with_trajectory(|h| {
        h.type_and_submit("remember the width");
        h.pump_until_screen_shows("width result");
        h.pump_until_turn_ends();
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Step 1");
        assert!(track(h).is_none());
        h.key(KeyCode::Tab);
        h.pump_until_screen_shows("Session total");
        let original = track(h).unwrap();
        leader(h, '<');
        assert_eq!(track(h).unwrap().x, original.x - 4);
        leader(h, '>');
        assert_eq!(track(h), Some(original));
        leader(h, '=');
        assert_eq!(track(h).unwrap().x, (WIDTH - original.width) / 2);
        let mut prefs = AgentTuiPreferences::default();
        prefs.keymap.insert(
            "global".into(),
            std::collections::BTreeMap::from([("move_divider_right".into(), vec!["f9".into()])]),
        );
        let (map, warnings) = Keymap::resolve(&prefs.keymap);
        assert!(warnings.is_empty(), "{warnings:?}");
        keymap::install(map);
        h.key(KeyCode::F(9));
        h.app.draw(&mut h.tui).unwrap();
        keymap::install(Keymap::default());
        let equal_plus_four = track(h).unwrap();
        assert_eq!(equal_plus_four.x, (WIDTH - original.width) / 2 + 4);

        mouse(h, Mouse::Down(Left), equal_plus_four.x + 1, original.y);
        mouse(h, Mouse::Drag(Left), 0, 2);
        assert_eq!(track(h).unwrap().x, 33);
        mouse(h, Mouse::Drag(Left), WIDTH - 1, 0);
        assert_eq!(track(h).unwrap().right(), WIDTH - 1 - 40);
        mouse(h, Mouse::Up(Left), 45, 4);
        let moved = track(h).unwrap();
        assert_eq!(moved.x, 44);
        assert!(!h.screen().contains("Range"));
        assert!(!h.screen().contains("Overview"));

        mouse(h, Mouse::Down(Left), moved.x, moved.y);
        h.key(KeyCode::Char('?'));
        h.pump_until_screen_shows("Trajectory shortcuts");
        assert!(track(h).is_none());
        mouse(h, Mouse::Up(Left), 1, 2);
        h.key(KeyCode::Esc);
        h.pump_until_screen_shows("Session total");
        assert_eq!(track(h), Some(moved));
        h.key(KeyCode::Char('/'));
        h.pump_until_screen_shows("Find");
        for ch in ['<', '>', '='] {
            h.key(KeyCode::Char(ch));
        }
        h.pump_until_screen_shows("<>=");
        assert!(track(h).is_none());
        h.key(KeyCode::Esc);
        h.tui.terminal.backend_mut().resize(93, HEIGHT);
        h.app.draw(&mut h.tui).unwrap();
        assert!(track(h).is_none());
        h.tui.terminal.backend_mut().resize(150, HEIGHT);
        h.app.draw(&mut h.tui).unwrap();
        assert!(track(h).unwrap().x > moved.x);
        h.tui.terminal.backend_mut().resize(WIDTH, HEIGHT);
        h.app.draw(&mut h.tui).unwrap();
        assert_eq!(track(h), Some(moved));

        h.key(KeyCode::Esc);
        h.pump_until_screen_shows("width result");
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Step 1");
        h.key(KeyCode::Char('='));
        h.pump_until_screen_shows("Zoomed");
        h.key(KeyCode::Enter);
        h.pump_until("the inspector to finish sliding", |h| track(h).is_some());
        assert_eq!(track(h).unwrap().x, moved.x);
        let (row, col) = h.find("Context");
        mouse(h, Mouse::Down(Left), col, row);
        mouse(h, Mouse::Up(Left), 0, 0);
        assert!(h.screen().contains("Overview"));
        h.click_on("Context");
        h.pump_until_screen_shows("Session total");
        assert_eq!(track(h).unwrap().x, moved.x);
    });
}

#[test]
fn trajectory_wrapped_buttons_own_their_rows_in_search_and_help() {
    Harness::owned(vec![assistant_events("inspect hints")]).with_trajectory(|h| {
        h.type_and_submit("read the trail");
        h.pump_until_screen_shows("inspect hints");
        h.pump_until_turn_ends();
        h.type_and_submit("/trajectory");
        h.pump_until_screen_shows("Step 1");
        h.tui.terminal.backend_mut().resize(34, 18);
        h.app.draw(&mut h.tui).unwrap();
        let (close, start) = h.find("close");
        let (detail, _) = h.find("detail");
        assert!(detail > close, "{}", h.screen());
        h.click(start + 6, close);
        assert!(h.screen().contains("detail"));
        h.click_on("find");
        assert!(h.screen().contains("Find"));
        h.send(AppEvent::Paste(format!("{}终点", "测试".repeat(50))));
        assert!(h.screen().contains("终点▏"), "{}", h.screen());
        h.click_on("cancel");
        assert!(!h.screen().contains("终点"));
        h.click_on("help");
        assert!(
            h.screen().contains("Trajectory shortcuts"),
            "{}",
            h.screen()
        );
        h.key(KeyCode::PageDown);
        h.app.draw(&mut h.tui).unwrap();
        assert!(h.screen().contains("close help"));
        h.click_on("close help");
        assert!(!h.screen().contains("Trajectory shortcuts"));
        h.click_on("detail");
        h.pump_until_screen_shows("Overview");
        h.tui.terminal.backend_mut().resize(18, 4);
        h.app.draw(&mut h.tui).unwrap();
        assert!(h.screen().contains("back"), "{}", h.screen());
        h.click_on("back");
        h.tui.terminal.backend_mut().resize(15, 12);
        h.app.draw(&mut h.tui).unwrap();
        assert!(h.screen().contains("List Ctx Fold"), "{}", h.screen());
        h.click_on("Fold");
        h.tui.terminal.backend_mut().resize(10, 12);
        h.app.draw(&mut h.tui).unwrap();
        assert!(h.screen().contains("Fold"), "{}", h.screen());
        h.key(KeyCode::Tab);
        h.tui.terminal.backend_mut().resize(WIDTH, HEIGHT);
        h.app.draw(&mut h.tui).unwrap();
        assert!(h.screen().contains("close"));
        h.key(KeyCode::Tab);
        h.pump_until_screen_shows("Session total");
        h.key(KeyCode::Char('?'));
        h.app.draw(&mut h.tui).unwrap();
        assert!(
            h.screen().contains("Equal widths") && h.screen().contains("Resize panes"),
            "{}",
            h.screen()
        );
    });
}
