mod panes;

use hanafubuki_agent::{
    AgentBackgroundTasks, AgentBackgroundWork, AgentSubagentState, AgentSubagentStatus,
    AgentTaskDetails as AgentDetails, AgentWakePause, AgentWakeState,
};
use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
};

use super::*;

fn fixture() -> Tasks {
    let root = AgentSessionId::new(1);
    let mut tasks = Tasks::new(root, Default::default());
    let child = |id, parent, depth, title: &str, status| AgentSubagentStatus {
        session_id: AgentSessionId::new(id),
        parent_session_id: AgentSessionId::new(parent),
        depth,
        title: title.into(),
        status,
        provider_id: "fixture".into(),
        model: "test-model".into(),
        reasoning_effort: None,
        last_answer: Some("The first pass is complete.".into()),
        state_since: Some(10_000),
    };
    tasks.ingest(Ok(TaskView {
        tasks: AgentBackgroundTasks {
            agents: vec![child(2,1,1,"explore_api",AgentSubagentState::Waiting),child(3,2,2,"check_tests",AgentSubagentState::Running)],
            terminals: vec![AgentBackgroundTerminal {
                owner: AgentSessionId::new(3), owner_title: Some("check_tests".into()),
                terminal: serde_json::from_value(serde_json::json!({
                    "executionId":12,"generation":1,"command":"cargo test --workspace","cwd":"/work/repo",
                    "status":"running","exitCode":null,"createdAtMs":20_000,"updatedAtMs":21_000,
                    "cleanupRequired":false,"recentOutput":["Running tests","test first ... ok","test second ... ok"]
                })).unwrap(),
            }], pending_wake_events: 2, wake: AgentWakeState::On,
            work: AgentBackgroundWork { agents: 2, terminals: 1 },
        },
        details: [(AgentSessionId::new(2),AgentDetails{task:"Inspect the API and delegate its tests.".into(),role:"explorer".into(),work:AgentBackgroundWork{agents:1,terminals:1}})].into(),
    }));
    tasks
}

fn press(tasks: &mut Tasks, key: KeyCode) -> Option<TaskAction> {
    tasks.key(KeyEvent::new(key, KeyModifiers::NONE))
}

fn screen(tasks: &mut Tasks) -> String {
    screen_at(tasks, 120, 24)
}

fn screen_at(tasks: &mut Tasks, width: u16, height: u16) -> String {
    let area = Rect::new(0, 0, width, height);
    let mut buffer = Buffer::empty(area);
    tasks.render(area, &mut buffer, 202_000);
    (0..area.height)
        .map(|y| row_text(&buffer, Rect::new(0, y, width, 1)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn row_text(buffer: &Buffer, rect: Rect) -> String {
    use unicode_width::UnicodeWidthStr;
    let mut line = String::new();
    let mut x = rect.x;
    while x < rect.right() {
        let symbol = buffer[(x, rect.y)].symbol();
        line.push_str(symbol);
        x += symbol.width().max(1) as u16;
    }
    line.trim_end().to_string()
}

#[test]
fn adaptive_layout_reserves_clocks_and_wraps_multilingual_details() {
    let mut tasks = fixture();
    let view = tasks.view.as_mut().unwrap();
    view.tasks.agents[1].title = "检查测试和日志 • check all of the integration tests".into();
    view.tasks.agents[1].depth = 18;
    let terminal = &mut view.tasks.terminals[0].terminal;
    terminal.command = "cargo test --workspace --all-features --test 检查输出\nprintf 结束".into();
    terminal.cwd = "/work/项目\n子目录".into();
    press(&mut tasks, KeyCode::Down);
    for (width, height) in [
        (140, 32),
        (100, 24),
        (80, 24),
        (50, 16),
        (32, 12),
        (100, 24),
    ] {
        let text = screen_at(&mut tasks, width, height);
        assert!(text.contains("检查") && text.contains("3m 12s"), "{text}");
        assert_eq!(tasks.selected(), 1);
        assert_eq!(tasks.screen.split, width >= 80);
    }
    press(&mut tasks, KeyCode::Right);
    let wide = screen_at(&mut tasks, 140, 32);
    assert!(wide.contains("printf 结束") && wide.contains("子目录"));
    assert_eq!(wide.matches("test second ... ok").count(), 1);
    assert!(!wide.contains("exit None"));
    insta::assert_snapshot!("tasks_medium", screen_at(&mut tasks, 80, 24));
    insta::assert_snapshot!("tasks_compact", screen_at(&mut tasks, 50, 16));
    insta::assert_snapshot!("tasks_small", screen_at(&mut tasks, 32, 12));
    press(&mut tasks, KeyCode::Enter);
    insta::assert_snapshot!("tasks_compact_details", screen_at(&mut tasks, 50, 16));
    assert!(screen_at(&mut tasks, 100, 24).contains("Working directory"));
}

#[test]
fn inactive_rows_have_no_clock_and_cleanup_is_not_counted_as_running() {
    let mut tasks = fixture();
    let view = tasks.view.as_mut().unwrap();
    view.tasks.agents[0].status = AgentSubagentState::Closed;
    view.tasks.agents[1].status = AgentSubagentState::Failed;
    view.tasks.terminals[0].terminal.cleanup_required = true;
    view.tasks.terminals[0].terminal.exit_code = Some(3);
    let agents = screen(&mut tasks);
    assert!(agents.contains("1 failed · 1 closed") && !agents.contains("3m 12s"));
    assert!(!agents.contains("x close"));
    assert!(tasks.next_frame().is_none());
    press(&mut tasks, KeyCode::Right);
    let terminals = screen(&mut tasks);
    assert!(terminals.contains("Cleanup required") && terminals.contains("Exit code 3"));
    assert!(!terminals.contains("running") && !terminals.contains("3m 02s"));
    assert!(tasks.next_frame().is_none());
}

#[test]
fn status_dots_keep_their_meaning_without_animation_or_a_selection_background() {
    use super::status::Status;
    use ratatui::style::{Color, Modifier};
    assert_eq!(Status::Failed.dot(0).style.fg, Some(Color::Red));
    assert_eq!(Status::Cleanup.dot(0).style.fg, Some(Color::Yellow));
    assert!(Status::Closed
        .dot(0)
        .style
        .add_modifier
        .contains(Modifier::DIM));
    for state in [Status::Waiting, Status::Running] {
        let bright = state.dot(0).style.fg;
        let faint = state.dot(600).style.fg;
        if crate::shimmer::supports_color_pulse() {
            assert_ne!(bright, faint);
        } else {
            assert_eq!(
                bright,
                Some(if state == Status::Waiting {
                    Color::Yellow
                } else {
                    Color::Green
                })
            );
        }
    }
    let mut tasks = fixture();
    let mut buf = Buffer::empty(Rect::new(0, 0, 100, 24));
    tasks.render(buf.area, &mut buf, 0);
    let list = tasks.screen.list;
    assert_eq!(buf[(list.x, list.y)].symbol(), "›");
    assert_eq!(buf[(list.x + 4, list.y)].bg, Color::Reset);
    assert!(tasks.next_frame().is_some());
}

#[test]
fn loading_failure_empty_and_refresh_remain_distinct() {
    let mut tasks = Tasks::new(AgentSessionId::new(1), None);
    tasks.loading = true;
    assert!(screen(&mut tasks).contains("Loading"));
    tasks.ingest(Err("read failed".into()));
    let text = screen(&mut tasks);
    assert!(text.contains("read failed") && !text.contains("No background tasks"));
    tasks.ingest(Ok(TaskView {
        tasks: AgentBackgroundTasks::idle(),
        details: Default::default(),
    }));
    let text = screen(&mut tasks);
    assert!(
        text.contains("No background tasks") && !text.contains("enter") && !text.contains("close")
    );
    tasks.ingest(Ok(fixture().view.unwrap()));
    tasks.loading = true;
    let text = screen(&mut tasks);
    assert!(text.contains("Refreshing") && text.contains("explore_api"));
    tasks.ingest(Err("refresh failed".into()));
    let text = screen(&mut tasks);
    assert!(text.contains("refresh failed") && text.contains("explore_api"));
}

#[test]
fn tree_details_and_paused_footer() {
    let mut tasks = fixture();
    insta::assert_snapshot!("tasks_tree", screen(&mut tasks));
    tasks.view.as_mut().unwrap().tasks.wake = AgentWakeState::Paused {
        reason: AgentWakePause::PersonInterrupted,
    };
    insta::assert_snapshot!("tasks_paused", screen(&mut tasks));
    assert!(matches!(
        press(&mut tasks, KeyCode::Char('r')),
        Some(TaskAction::Control(AgentTaskAction::Resume))
    ));
    assert!(
        matches!(press(&mut tasks,KeyCode::Enter),Some(TaskAction::Open(id)) if id==AgentSessionId::new(2))
    );
}

#[test]
fn agent_close_requires_confirmation_and_shows_descendants() {
    let mut tasks = fixture();
    assert!(press(&mut tasks, KeyCode::Char('x')).is_none());
    insta::assert_snapshot!("tasks_close_agent", screen(&mut tasks));
    assert!(press(&mut tasks, KeyCode::Enter).is_none());
    assert!(tasks.confirmation.is_none());
    press(&mut tasks, KeyCode::Char('x'));
    press(&mut tasks, KeyCode::Tab);
    assert!(
        matches!(press(&mut tasks,KeyCode::Enter),Some(TaskAction::Control(AgentTaskAction::CloseAgent{session_id:id})) if id==AgentSessionId::new(2))
    );
}

#[test]
fn terminals_show_a_preview_and_confirm_stops_by_owner() {
    let mut tasks = fixture();
    press(&mut tasks, KeyCode::Tab);
    insta::assert_snapshot!("tasks_terminal", screen(&mut tasks));
    press(&mut tasks, KeyCode::Char('x'));
    insta::assert_snapshot!("tasks_close_terminal", screen(&mut tasks));
    assert!(
        matches!(press(&mut tasks,KeyCode::Char('y')),Some(TaskAction::Control(AgentTaskAction::CloseTerminal(t))) if t.owner==AgentSessionId::new(3))
    );
    tasks.control_done(Ok(()));
    press(&mut tasks, KeyCode::Char('X'));
    assert!(tasks.confirmation.is_some());
    press(&mut tasks, KeyCode::Esc);
    tasks.view.as_mut().unwrap().tasks.terminals[0].owner = tasks.root;
    press(&mut tasks, KeyCode::Char('X'));
    assert!(matches!(
        press(&mut tasks, KeyCode::Char('y')),
        Some(TaskAction::Control(
            AgentTaskAction::CloseRootTerminals { .. }
        ))
    ));
    assert!(matches!(
        press(&mut tasks, KeyCode::Esc),
        Some(TaskAction::Leave)
    ));
}

#[test]
fn terminal_selection_stays_visible_with_silent_and_mixed_output_rows() {
    for mixed in [false, true] {
        let mut tasks = fixture();
        let terminal = tasks.view.as_ref().unwrap().tasks.terminals[0].clone();
        tasks.view.as_mut().unwrap().tasks.terminals = (0..12)
            .map(|index| {
                let mut terminal = terminal.clone();
                terminal.terminal.command = format!("task-{index}");
                terminal.terminal.recent_output = if mixed {
                    vec!["output".into(); index % 4]
                } else {
                    vec![]
                };
                terminal
            })
            .collect();
        press(&mut tasks, KeyCode::Tab);
        for selected in 0..12 {
            let screen = screen(&mut tasks);
            assert!(
                screen.contains(&format!("› • #12  task-{selected}")),
                "{screen}"
            );
            press(&mut tasks, KeyCode::Down);
        }
    }
}

#[test]
fn mouse_switches_sections_and_confirms_at_stable_button_positions() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    let mut tasks = fixture();
    let pointer = |kind, column, row| MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    screen(&mut tasks);
    // Tabs sit directly below the title.
    click_at(
        &mut tasks,
        pointer(MouseEventKind::Down(MouseButton::Left), 16, 1),
    );
    assert!(screen(&mut tasks).contains("Terminal #12"));
    press(&mut tasks, KeyCode::Char('x'));
    let before = screen(&mut tasks);
    let (y, row) = before
        .lines()
        .enumerate()
        .find(|(_, row)| row.contains("Yes, stop"))
        .unwrap();
    let column = |line: &str, label: &str| line[..line.find(label).unwrap()].chars().count() as u16;
    let x = column(row, "Yes, stop");
    tasks.mouse(pointer(MouseEventKind::ScrollDown, x, y as u16));
    let after = screen(&mut tasks);
    let selected = after.lines().nth(y).unwrap();
    assert!(selected.contains("› Yes, stop"));
    assert_eq!(column(selected, "Yes, stop"), x);
    assert!(after
        .lines()
        .nth(y - 1)
        .unwrap()
        .contains("No, keep running"));
    assert!(matches!(
        click_at(
            &mut tasks,
            pointer(MouseEventKind::Down(MouseButton::Left), x, y as u16)
        ),
        Some(TaskAction::Control(AgentTaskAction::CloseTerminal(_)))
    ));
}

#[test]
fn idle_agents_have_no_running_clock() {
    let mut tasks = fixture();
    tasks.view.as_mut().unwrap().tasks.agents[0].status = AgentSubagentState::Idle;
    let text = screen(&mut tasks);
    assert!(text.contains("Idle"));
    assert!(!text
        .lines()
        .find(|line| line.contains("explore_api"))
        .unwrap()
        .contains("3m"));
}

#[test]
fn arrows_select_sections_and_tab_cycles_without_letter_shortcuts() {
    let mut tasks = fixture();
    press(&mut tasks, KeyCode::Down);
    for key in [KeyCode::Char('t'), KeyCode::Left] {
        press(&mut tasks, key);
        assert_eq!((tasks.section, tasks.selected()), (Section::Agents, 1));
    }
    press(&mut tasks, KeyCode::Right);
    assert_eq!((tasks.section, tasks.selected()), (Section::Terminals, 0));
    press(&mut tasks, KeyCode::Char('a'));
    assert_eq!(tasks.section, Section::Terminals);
    press(&mut tasks, KeyCode::Left);
    assert_eq!(tasks.section, Section::Agents);
    press(&mut tasks, KeyCode::Tab);
    assert_eq!(tasks.section, Section::Terminals);
    press(&mut tasks, KeyCode::BackTab);
    assert_eq!(tasks.section, Section::Agents);
}

#[test]
fn wrapped_footer_keys_are_highlighted_and_each_visible_hint_remains_clickable() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::style::Modifier;

    for width in [120, 50, 32] {
        let mut tasks = fixture();
        let area = Rect::new(0, 0, width, 24);
        let mut buf = Buffer::empty(area);
        tasks.render(area, &mut buf, 0);
        let hint = |label: &str| {
            (0..area.height)
                .find_map(|row| {
                    let line: String = (0..width).map(|x| buf[(x, row)].symbol()).collect();
                    let byte = line.find(label)?;
                    Some((line[..byte].chars().count() as u16, row))
                })
                .expect("visible footer hint")
        };
        let click = |(column, row)| MouseEvent {
            column,
            row,
            kind: MouseEventKind::Down(MouseButton::Left),
            modifiers: KeyModifiers::NONE,
        };
        let (x, y) = hint("←/→ switch");
        assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));
        assert!(buf[(x + 4, y)].modifier.contains(Modifier::DIM));
        click_at(&mut tasks, click((x + 4, y)));
        assert_eq!(tasks.section, Section::Terminals);
        if width >= 32 {
            click_at(&mut tasks, click(hint("←/→ switch")));
            assert_eq!(tasks.section, Section::Agents);
        }
        assert!(matches!(
            click_at(&mut tasks, click(hint("esc back"))),
            Some(TaskAction::Leave)
        ));
    }
}

#[test]
fn retained_output_is_not_a_live_terminal_and_stale_confirmation_is_dismissed() {
    let mut tasks = fixture();
    press(&mut tasks, KeyCode::Right);
    press(&mut tasks, KeyCode::Char('x'));
    assert!(tasks.confirmation.is_some());
    let mut view = tasks.view.clone().unwrap();
    let mut ended = view.tasks.terminals[0].clone();
    ended.terminal.status = serde_json::from_value(serde_json::json!("exited")).unwrap();
    view.tasks.terminals.extend(vec![ended.clone(); 3]);
    tasks.ingest(Ok(view));
    assert_eq!(tasks.view.as_ref().unwrap().tasks.terminals.len(), 1);
    let mut view = tasks.view.clone().unwrap();
    view.tasks.terminals = vec![ended.clone()];
    tasks.ingest(Ok(view));
    assert!(tasks.view.as_ref().unwrap().tasks.terminals.is_empty());
    assert!(tasks.confirmation.is_none());
    let mut view = tasks.view.clone().unwrap();
    ended.terminal.cleanup_required = true;
    view.tasks.terminals.push(ended);
    tasks.ingest(Ok(view));
    assert_eq!(tasks.view.unwrap().tasks.terminals.len(), 1);
}

#[test]
fn the_first_successful_refresh_respects_explicit_and_manual_sections() {
    let mut terminals = fixture().view.unwrap();
    terminals.tasks.agents.clear();
    let root = AgentSessionId::new(1);
    let mut tasks = Tasks::new(root, None);
    tasks.ingest(Err("read failed".into()));
    tasks.ingest(Ok(terminals.clone()));
    assert_eq!(tasks.section, Section::Terminals);
    tasks.ingest(Ok(fixture().view.unwrap()));
    assert_eq!(tasks.section, Section::Terminals);
    let mut explicit = Tasks::new(root, Some(Section::Agents));
    explicit.ingest(Ok(terminals.clone()));
    assert_eq!(explicit.section, Section::Agents);
    let mut manual = Tasks::new(root, None);
    press(&mut manual, KeyCode::Left);
    manual.ingest(Ok(terminals));
    assert_eq!(manual.section, Section::Agents);
    let mut empty = Tasks::new(root, None);
    empty.ingest(Ok(TaskView {
        tasks: hanafubuki_agent::AgentBackgroundTasks::idle(),
        details: Default::default(),
    }));
    assert_eq!(empty.section, Section::Agents);
}

#[test]
fn refresh_tracks_both_selections_and_invalidates_replaced_targets() {
    use hanafubuki_agent_execution::{AgentExecutionGeneration, AgentExecutionId};
    let mut tasks = fixture();
    let mut view = tasks.view.clone().unwrap();
    let row = view.tasks.terminals[0].clone();
    view.tasks.terminals = (12..=14)
        .map(|id| {
            let mut row = row.clone();
            row.terminal.execution_id = AgentExecutionId::from_untrusted(id).unwrap();
            row
        })
        .collect();
    tasks.ingest(Ok(view.clone()));
    for key in [
        KeyCode::Down,
        KeyCode::Tab,
        KeyCode::Down,
        KeyCode::Char('x'),
    ] {
        press(&mut tasks, key);
    }
    view.tasks.terminals.remove(0);
    view.tasks.agents.remove(0);
    tasks.ingest(Ok(view.clone()));
    assert_eq!(tasks.selected(), 0);
    assert!(tasks.confirmation.is_some());
    view.tasks.terminals[0].terminal.generation =
        AgentExecutionGeneration::from_untrusted(2).unwrap();
    tasks.ingest(Ok(view.clone()));
    assert!(tasks.confirmation.is_none());
    assert!(press(&mut tasks, KeyCode::Char('y')).is_none());
    press(&mut tasks, KeyCode::Down);
    press(&mut tasks, KeyCode::Left);
    assert!(
        matches!(press(&mut tasks, KeyCode::Enter), Some(TaskAction::Open(id)) if id.value() == 3)
    );
    press(&mut tasks, KeyCode::Char('x'));
    view.tasks.agents[0].status = AgentSubagentState::Closed;
    tasks.ingest(Ok(view.clone()));
    assert!(tasks.confirmation.is_none());
    press(&mut tasks, KeyCode::Right);
    assert_eq!(tasks.selected(), 1);
    view.tasks.terminals.pop();
    tasks.ingest(Ok(view));
    assert_eq!(tasks.selected(), 0);
}

fn click_at(tasks: &mut Tasks, mouse: ratatui::crossterm::event::MouseEvent) -> Option<TaskAction> {
    use ratatui::crossterm::event::{MouseButton, MouseEventKind};
    assert!(tasks.mouse(mouse).is_none());
    tasks.mouse(ratatui::crossterm::event::MouseEvent {
        kind: MouseEventKind::Up(MouseButton::Left),
        ..mouse
    })
}

fn pointer(
    kind: ratatui::crossterm::event::MouseEventKind,
    rect: Rect,
) -> ratatui::crossterm::event::MouseEvent {
    ratatui::crossterm::event::MouseEvent {
        kind,
        column: rect.x,
        row: rect.y,
        modifiers: KeyModifiers::NONE,
    }
}

fn click(tasks: &mut Tasks, target: Target) -> Option<TaskAction> {
    use ratatui::crossterm::event::{MouseButton, MouseEventKind};
    let rect = tasks
        .screen
        .hits
        .iter()
        .find(|(_, hit)| *hit == target)
        .expect("visible target")
        .0;
    assert!(tasks.hover_targets().any(|area| area == rect));
    click_at(
        tasks,
        pointer(MouseEventKind::Down(MouseButton::Left), rect),
    )
}

#[test]
fn related_links_jump_in_place_but_only_the_open_link_enters_a_conversation() {
    use ratatui::crossterm::event::{MouseButton, MouseEventKind};
    let mut tasks = fixture();
    screen(&mut tasks);
    press(&mut tasks, KeyCode::Char(']'));
    assert!(screen(&mut tasks).contains("enter jump"));
    assert!(
        matches!(click(&mut tasks, Target::Primary), Some(TaskAction::Open(id)) if id.value()==2)
    );
    press(&mut tasks, KeyCode::Char(']'));
    screen(&mut tasks);
    assert!(click(&mut tasks, Target::Key(KeyCode::Enter)).is_none());
    assert_eq!(tasks.selected(), 1);
    screen(&mut tasks);
    let details = tasks.screen.details;
    assert!(tasks
        .mouse(pointer(MouseEventKind::Down(MouseButton::Left), details))
        .is_none());
    assert_eq!(tasks.selected(), 1);
    let target = tasks.view.as_ref().unwrap().tasks.terminals[0].target();
    assert!(click(
        &mut tasks,
        Target::Related(links::Related::Terminal(target))
    )
    .is_none());
    assert_eq!(tasks.section, Section::Terminals);
    screen(&mut tasks);
    press(&mut tasks, KeyCode::Char('['));
    assert!(press(&mut tasks, KeyCode::Enter).is_none());
    assert_eq!((tasks.section, tasks.selected()), (Section::Agents, 1));
    screen(&mut tasks);
    click(&mut tasks, Target::Row(0));
    screen(&mut tasks);
    let id = AgentSessionId::new(3);
    click(&mut tasks, Target::Related(links::Related::Agent(id)));
    assert_eq!(tasks.selected(), 1);
}

#[test]
fn narrow_details_page_by_height_and_modal_input_stays_in_its_layer() {
    use ratatui::crossterm::event::MouseEventKind;
    let mut tasks = fixture();
    tasks.view.as_mut().unwrap().tasks.agents[0].last_answer = Some("long line\n".repeat(30));
    let small = |tasks: &mut Tasks| screen_at(tasks, 32, 12);
    assert!(small(&mut tasks).contains("enter details"));
    assert!(press(&mut tasks, KeyCode::Enter).is_none());
    small(&mut tasks);
    let page = usize::from(tasks.screen.details.height);
    press(&mut tasks, KeyCode::PageDown);
    assert_eq!(tasks.detail_scroll, page);
    tasks.mouse(pointer(MouseEventKind::ScrollDown, tasks.screen.details));
    assert_eq!(tasks.detail_scroll, page + 1);
    press(&mut tasks, KeyCode::End);
    press(&mut tasks, KeyCode::Down);
    assert_eq!(tasks.detail_scroll, tasks.screen.detail_max);
    press(&mut tasks, KeyCode::Home);
    press(&mut tasks, KeyCode::Char(']'));
    assert!(small(&mut tasks).contains("› check_tests"));
    assert!(press(&mut tasks, KeyCode::Esc).is_none());
    let reading = tasks.detail_scroll;
    press(&mut tasks, KeyCode::Char('?'));
    let help = small(&mut tasks);
    assert!(
        help.contains("esc close help") && help.contains("tab/shift+tab"),
        "{help}"
    );
    for key in [KeyCode::Tab, KeyCode::Char('x'), KeyCode::Char('X')] {
        assert!(press(&mut tasks, key).is_none());
    }
    tasks.mouse(pointer(MouseEventKind::ScrollDown, tasks.screen.details));
    assert_eq!(tasks.help, Some(1));
    assert_eq!(tasks.detail_scroll, reading);
    assert!(tasks.confirmation.is_none());
    assert!(click(&mut tasks, Target::Key(KeyCode::Esc)).is_none());
    assert!(tasks.help.is_none() && tasks.in_details);
    small(&mut tasks);
    press(&mut tasks, KeyCode::Char('x'));
    press(&mut tasks, KeyCode::Char('?'));
    assert!(tasks.help.is_none());
    tasks.mouse(pointer(MouseEventKind::ScrollUp, tasks.screen.details));
    assert_eq!(tasks.detail_scroll, reading);
    assert!(press(&mut tasks, KeyCode::Esc).is_none());
    assert!(tasks.in_details && tasks.confirmation.is_none());
    assert!(press(&mut tasks, KeyCode::Esc).is_none());
    assert!(!tasks.in_details);
    assert!(matches!(
        press(&mut tasks, KeyCode::Esc),
        Some(TaskAction::Leave)
    ));
}

#[test]
fn a_batch_is_bound_to_all_confirmed_owners_and_generations() {
    use hanafubuki_agent_execution::AgentExecutionId;
    let mut tasks = fixture();
    press(&mut tasks, KeyCode::Right);
    assert!(screen(&mut tasks).contains("stop all terminals"));
    let mut view = tasks.view.clone().unwrap();
    let mut root = view.tasks.terminals[0].clone();
    root.owner = tasks.root;
    root.terminal.execution_id = AgentExecutionId::from_untrusted(22).unwrap();
    view.tasks.terminals.push(root.clone());
    tasks.ingest(Ok(view.clone()));
    assert!(screen(&mut tasks).contains("X stop all terminals"));
    press(&mut tasks, KeyCode::Char('X'));
    let modal = screen(&mut tasks);
    assert!(modal.contains("Each affected conversation"));
    assert!(press(&mut tasks, KeyCode::Enter).is_none());
    press(&mut tasks, KeyCode::Char('X'));
    view.tasks.terminals[1].terminal.execution_id = AgentExecutionId::from_untrusted(23).unwrap();
    tasks.ingest(Ok(view.clone()));
    assert!(screen(&mut tasks).contains("Tasks changed."));
    assert!(press(&mut tasks, KeyCode::Char('y')).is_none());
    press(&mut tasks, KeyCode::Char('X'));
    let Some(TaskAction::Control(AgentTaskAction::CloseRootTerminals { targets })) =
        press(&mut tasks, KeyCode::Char('y'))
    else {
        panic!("missing batch")
    };
    assert_eq!(
        targets,
        [
            view.tasks.terminals[0].target(),
            view.tasks.terminals[1].target()
        ]
    );
    assert!(screen(&mut tasks).contains("Applying change"));
    press(&mut tasks, KeyCode::Char('x'));
    assert!(tasks.confirmation.is_none());
    tasks.control_done(Err("Stop failed".into()));
    assert!(screen(&mut tasks).contains("Stop failed"));
    assert_eq!(tasks.selected(), 0);
    press(&mut tasks, KeyCode::Char('x'));
    press(&mut tasks, KeyCode::Char('y'));
    tasks.control_done(Ok(()));
    view.tasks.terminals.remove(0);
    tasks.ingest(Ok(view));
    let text = screen(&mut tasks);
    assert!(text.contains("Stopped terminal #12.") && text.contains("Terminal #23"));
}

#[test]
fn wake_recovery_is_available_only_for_a_paused_queue_and_reports_the_outcome() {
    let mut tasks = fixture();
    for state in [AgentWakeState::On, AgentWakeState::Off] {
        tasks.view.as_mut().unwrap().tasks.wake = state;
        assert!(press(&mut tasks, KeyCode::Char('r')).is_none());
        assert!(!screen(&mut tasks).contains("resume wakes"));
    }
    tasks.view.as_mut().unwrap().tasks.wake = AgentWakeState::Paused {
        reason: AgentWakePause::RunawayBound,
    };
    assert!(screen(&mut tasks).contains("wake limit reached"));
    assert!(matches!(
        click(&mut tasks, Target::Key(KeyCode::Char('r'))),
        Some(TaskAction::Control(AgentTaskAction::Resume))
    ));
    assert!(press(&mut tasks, KeyCode::Char('r')).is_none());
    tasks.control_done(Ok(()));
    tasks.ingest(Ok(fixture().view.unwrap()));
    assert!(screen(&mut tasks).contains("Background wakes resumed."));
}

fn output_read(tasks: &mut Tasks) -> OutputRead {
    press(tasks, KeyCode::Right);
    screen(tasks);
    let Some(TaskAction::ReadOutput(read)) = click(tasks, Target::Primary) else {
        panic!("missing output request")
    };
    read
}

fn output_chunk(read: &OutputRead, text: &str) -> hanafubuki_agent_execution::AgentExecutionOutput {
    use hanafubuki_agent_execution::{
        AgentExecutionOutput, AgentExecutionOutputChunk, AgentExecutionOutputStream,
        AgentExecutionStatus,
    };
    AgentExecutionOutput {
        execution_id: read.target.execution_id,
        status: AgentExecutionStatus::Running,
        exit_code: None,
        chunks: if text.is_empty() {
            vec![]
        } else {
            vec![AgentExecutionOutputChunk {
                stream: AgentExecutionOutputStream::Stdout,
                text: text.into(),
            }]
        },
        start_offset: read.offset,
        next_offset: read.offset + text.len() as u64,
        truncated: false,
        terminal_size: None,
        resizes: vec![],
    }
}

#[test]
fn output_follows_without_moving_a_paused_reader_and_ends_on_its_original_target() {
    use ratatui::crossterm::event::MouseEventKind;
    let mut tasks = fixture();
    let read = output_read(&mut tasks);
    let lines = (1..=44)
        .map(|n| format!("第 {n:02} 行\n"))
        .collect::<String>();
    let next = tasks
        .output_page(read.id, Ok(Some(output_chunk(&read, &lines))))
        .unwrap();
    assert_eq!(next.offset, lines.len() as u64);
    let small = |tasks: &mut Tasks| screen_at(tasks, 50, 16);
    let first = small(&mut tasks);
    assert!(first.contains("Following output") && first.contains("第 44 行"));
    tasks.mouse(pointer(MouseEventKind::ScrollUp, tasks.screen.details));
    let paused = small(&mut tasks);
    assert!(
        paused.contains("Paused") && !paused.contains("第 44 行"),
        "{paused}"
    );
    let latest = tasks
        .output_page(next.id, Ok(Some(output_chunk(&next, "第 45 行\n"))))
        .unwrap();
    assert_eq!(small(&mut tasks), paused);
    press(&mut tasks, KeyCode::Home);
    assert!(small(&mut tasks).contains("第 01 行"));
    let height = tasks.screen.details.height;
    press(&mut tasks, KeyCode::PageDown);
    let expected = format!("第 {:02} 行", height + 1);
    assert!(small(&mut tasks).contains(&expected));
    assert!(screen_at(&mut tasks, 100, 24).contains(&expected));
    press(&mut tasks, KeyCode::End);
    assert!(small(&mut tasks).contains("第 45 行"));
    let mut replacement = fixture().view.unwrap();
    replacement.tasks.terminals[0].terminal.execution_id =
        hanafubuki_agent_execution::AgentExecutionId::from_untrusted(22).unwrap();
    tasks.ingest(Ok(replacement));
    let shown = small(&mut tasks);
    assert!(shown.contains("#12") && !shown.contains("x stop"));
    press(&mut tasks, KeyCode::Char('x'));
    assert!(tasks.confirmation.is_none());
    let mut last = output_chunk(&latest, "finished\n");
    last.exit_code = Some(3);
    last.status = hanafubuki_agent_execution::AgentExecutionStatus::Exited;
    let drain = tasks.output_page(latest.id, Ok(Some(last))).unwrap();
    assert!(tasks.output_page(drain.id, Ok(None)).is_none());
    let ended = small(&mut tasks);
    assert!(ended.contains("Output ended · exit 3") && ended.contains("finished"));
    assert!(tasks.next_frame().is_none());
    assert!(press(&mut tasks, KeyCode::Esc).is_none());
    assert!(screen(&mut tasks).contains("Terminal #22"));
}

#[test]
fn output_joins_controls_preserves_blank_and_wrapped_lines_and_marks_lost_bytes() {
    let mut tasks = fixture();
    let read = output_read(&mut tasks);
    let mut first = output_chunk(&read, "中文\n\n\x1b]52;c;secret\x07progress 10%\r\x1b[");
    first.truncated = true;
    first.start_offset += 1000;
    first.next_offset += 1000;
    let next = tasks.output_page(read.id, Ok(Some(first))).unwrap();
    let body = format!("2Kdone\n{}end\n", "界".repeat(20));
    let idle = tasks
        .output_page(next.id, Ok(Some(output_chunk(&next, &body))))
        .unwrap();
    let final_read = tasks
        .output_page(idle.id, Ok(Some(output_chunk(&idle, ""))))
        .unwrap();
    assert!(final_read.idle);
    assert_eq!(final_read.offset, idle.offset);
    let text = screen_at(&mut tasks, 32, 16);
    assert!(
        text.contains("Earlier output unavailable") && text.contains("中文\n\n done"),
        "{text}"
    );
    assert!(
        text.contains("界界end") && !text.contains("secret") && !text.contains("progress"),
        "{text}"
    );
    insta::assert_snapshot!("tasks_output", text);
    assert!(tasks
        .output_page(final_read.id, Err("reader stopped".into()))
        .is_none());
    let failed = screen(&mut tasks);
    assert!(
        failed.contains("Read failed")
            && failed.contains("reader stopped")
            && failed.contains("done")
    );
}

#[test]
fn leaving_or_disconnecting_cancels_the_read_and_rejects_its_late_result() {
    use tokio::sync::oneshot::error::TryRecvError;
    let mut tasks = fixture();
    let mut previous = output_read(&mut tasks);
    press(&mut tasks, KeyCode::Esc);
    assert_eq!(previous.cancelled.try_recv(), Err(TryRecvError::Closed));
    let mut current = output_read(&mut tasks);
    assert!(tasks
        .output_page(
            previous.id,
            Ok(Some(output_chunk(&previous, "late result")))
        )
        .is_none());
    assert!(!screen(&mut tasks).contains("late result"));
    tasks.disconnect();
    assert_eq!(current.cancelled.try_recv(), Err(TryRecvError::Closed));
    assert!(tasks.output_page(current.id, Ok(None)).is_none());
    assert!(screen(&mut tasks).contains("Connection lost"));
    press(&mut tasks, KeyCode::Esc);
    let again = output_read(&mut tasks);
    assert_eq!(again.offset, 0);
    assert!(tasks.output_page(again.id, Ok(None)).is_none());
    assert!(screen(&mut tasks).contains("terminal released"));
}

#[test]
fn eviction_keeps_the_paused_row_and_reindexes_only_the_visible_tail() {
    use hanafubuki_agent_execution::EXEC_RETAINED_OUTPUT_BYTES;
    let mut tasks = fixture();
    let read = output_read(&mut tasks);
    let prefix = "discarded\nkeep this row\n";
    let mut old = prefix.to_owned();
    old.push_str(
        &("x".repeat(127) + "\n").repeat((EXEC_RETAINED_OUTPUT_BYTES - prefix.len()) / 128),
    );
    old.push_str(&"a".repeat(EXEC_RETAINED_OUTPUT_BYTES - old.len() - 1));
    old.push('\n');
    let next = tasks
        .output_page(read.id, Ok(Some(output_chunk(&read, &old))))
        .unwrap();
    screen(&mut tasks);
    press(&mut tasks, KeyCode::Home);
    press(&mut tasks, KeyCode::Down);
    let before = screen(&mut tasks);
    assert!(before.contains("keep this row") && !before.contains("discarded"));
    let last = tasks
        .output_page(next.id, Ok(Some(output_chunk(&next, "added\n"))))
        .unwrap();
    let shifted = screen(&mut tasks);
    assert!(shifted.contains("Earlier output unavailable") && shifted.contains("keep this row"));
    tasks.output_page(last.id, Ok(Some(output_chunk(&last, "final text\n"))));
    assert!(!screen(&mut tasks).contains("keep this row"));
    press(&mut tasks, KeyCode::End);
    let end = screen(&mut tasks);
    assert!(end.contains("added\n  final text"), "{end}");
}

#[test]
fn an_open_output_goes_back_through_each_breadcrumb_but_keeps_its_own_title() {
    let mut tasks = fixture();
    let read = output_read(&mut tasks);
    tasks.output_page(read.id, Ok(Some(output_chunk(&read, "first line\n"))));
    let shown = screen(&mut tasks);
    assert!(
        shown.contains("Background tasks › Terminals › #"),
        "{shown}"
    );
    // The terminal's own title is where the reader is, not a link.
    assert!(
        !tasks
            .screen
            .hits
            .iter()
            .any(|(_, hit)| matches!(hit, Target::Ancestor(index) if *index == 2)),
        "the page's own title is not a way back"
    );
    assert!(tasks.output.is_some());
    for ancestor in [0, 1] {
        let mut tasks = fixture();
        let read = output_read(&mut tasks);
        tasks.output_page(read.id, Ok(Some(output_chunk(&read, "first line\n"))));
        screen(&mut tasks);
        assert!(click(&mut tasks, Target::Ancestor(ancestor)).is_none());
        assert!(
            tasks.output.is_none(),
            "ancestor {ancestor} kept the output"
        );
        // The list it returns to is the one the reader left.
        assert!(screen(&mut tasks).contains("Background tasks"));
    }
}

#[test]
fn a_narrow_output_page_names_its_terminal_without_a_trail_to_click() {
    let mut tasks = fixture();
    let read = output_read(&mut tasks);
    tasks.output_page(read.id, Ok(Some(output_chunk(&read, "first line\n"))));
    let shown = screen_at(&mut tasks, 28, 24);
    assert!(shown.contains("Terminal #"), "{shown}");
    assert!(!shown.contains("Background tasks ›"), "{shown}");
    assert!(
        !tasks
            .screen
            .hits
            .iter()
            .any(|(_, hit)| matches!(hit, Target::Ancestor(_))),
        "a one-title trail has no ancestor to click"
    );
}
