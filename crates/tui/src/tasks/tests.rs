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
                    "cleanupRequired":false,"recentOutput":["Compiling example","Running tests","test first ... ok","test second ... ok"]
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

fn screen(tasks: &Tasks) -> String {
    let area = Rect::new(0, 0, 120, 24);
    let mut buffer = Buffer::empty(area);
    tasks.render(area, &mut buffer, 202_000);
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn tree_details_and_paused_footer() {
    let mut tasks = fixture();
    insta::assert_snapshot!("tasks_tree", screen(&tasks));
    tasks.view.as_mut().unwrap().tasks.wake = AgentWakeState::Paused {
        reason: AgentWakePause::PersonInterrupted,
    };
    insta::assert_snapshot!("tasks_paused", screen(&tasks));
    assert!(matches!(
        press(&mut tasks, KeyCode::Char('r')),
        Some(TaskAction::Resume)
    ));
    assert!(
        matches!(press(&mut tasks,KeyCode::Enter),Some(TaskAction::Open(id)) if id==AgentSessionId::new(2))
    );
}

#[test]
fn agent_close_requires_confirmation_and_shows_descendants() {
    let mut tasks = fixture();
    assert!(press(&mut tasks, KeyCode::Char('x')).is_none());
    insta::assert_snapshot!("tasks_close_agent", screen(&tasks));
    assert!(press(&mut tasks, KeyCode::Enter).is_none());
    assert!(tasks.confirmation.is_none());
    press(&mut tasks, KeyCode::Char('x'));
    press(&mut tasks, KeyCode::Tab);
    assert!(
        matches!(press(&mut tasks,KeyCode::Enter),Some(TaskAction::CloseAgent(id)) if id==AgentSessionId::new(2))
    );
}

#[test]
fn terminals_expand_close_and_stop_all() {
    let mut tasks = fixture();
    press(&mut tasks, KeyCode::Tab);
    press(&mut tasks, KeyCode::Enter);
    insta::assert_snapshot!("tasks_terminal", screen(&tasks));
    press(&mut tasks, KeyCode::Char('x'));
    insta::assert_snapshot!("tasks_close_terminal", screen(&tasks));
    assert!(
        matches!(press(&mut tasks,KeyCode::Char('y')),Some(TaskAction::CloseTerminal(t)) if t.owner==AgentSessionId::new(3))
    );
    press(&mut tasks, KeyCode::Char('X'));
    assert!(matches!(
        press(&mut tasks, KeyCode::Char('y')),
        Some(TaskAction::CloseTerminals)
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
            let screen = screen(&tasks);
            assert!(
                screen.contains(&format!("› #12 task-{selected}")),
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
    screen(&tasks);
    // The title, a blank row, then the tabs.
    tasks.mouse(pointer(MouseEventKind::Down(MouseButton::Left), 13, 2));
    assert!(screen(&tasks).contains("Terminals · 1/1"));
    press(&mut tasks, KeyCode::Char('x'));
    let before = screen(&tasks);
    let (y, row) = before
        .lines()
        .enumerate()
        .find(|(_, row)| row.contains("Yes, close"))
        .unwrap();
    let column = |line: &str, label: &str| line[..line.find(label).unwrap()].chars().count() as u16;
    let x = column(row, "Yes, close");
    tasks.mouse(pointer(MouseEventKind::ScrollDown, x, y as u16));
    let after = screen(&tasks);
    let selected = after.lines().nth(y).unwrap();
    assert!(selected.contains("› Yes, close"));
    assert_eq!(column(selected, "Yes, close"), x);
    assert!(after
        .lines()
        .nth(y - 1)
        .unwrap()
        .contains("No, keep running"));
    assert!(matches!(
        tasks.mouse(pointer(
            MouseEventKind::Down(MouseButton::Left),
            x,
            y as u16
        )),
        Some(TaskAction::CloseTerminal(_))
    ));
}

#[test]
fn idle_agents_have_no_running_clock() {
    let mut tasks = fixture();
    tasks.view.as_mut().unwrap().tasks.agents[0].status = AgentSubagentState::Idle;
    assert!(screen(&tasks).contains("explore_api  idle · test-model"));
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

    for width in [120, 32, 15] {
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
        let (x, y) = hint("→ terminals");
        assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));
        assert!(buf[(x + 2, y)].modifier.contains(Modifier::DIM));
        tasks.mouse(click((x + 2, y)));
        assert_eq!(tasks.section, Section::Terminals);
        if width >= 32 {
            tasks.mouse(click(hint("tab switch section")));
            assert_eq!(tasks.section, Section::Agents);
        }
        assert!(matches!(
            tasks.mouse(click(hint("esc return"))),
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
