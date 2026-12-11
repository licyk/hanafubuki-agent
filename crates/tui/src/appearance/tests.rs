// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use std::sync::mpsc::{channel, Receiver};

use hanafubuki_agent::{AgentCompressionSummary, AgentGoal, AgentSessionId};
use insta::assert_snapshot;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::BottomPaneView;
use crate::render::highlight::{resolve_theme_by_name, set_syntax_theme};

#[test]
fn the_footer_counts_terminals_then_agents_then_warnings() {
    use hanafubuki_agent::{AgentBackgroundStatus, AgentBackgroundWork, AgentWakeState};
    let mut appearance = appearance(&[], &[]);
    let mut status = status();
    let counts = |appearance: &Appearance| -> Vec<String> {
        appearance
            .side_counts()
            .iter()
            .map(|count| format!("{:?}: {}", count.item, count.text()))
            .collect()
    };

    // Nothing at all: the right side is empty.
    status.tree_background = None;
    appearance.values_mut().status = Some(status.clone());
    assert!(counts(&appearance).is_empty());

    // Counts in the order the footer shows them, the zero ones left out.
    for (agents, terminals, expected) in [
        (0, 1, vec!["Terminals: 1 terminal"]),
        (1, 0, vec!["Agents: 1 agent"]),
        (2, 1, vec!["Terminals: 1 terminal", "Agents: 2 agents"]),
    ] {
        status.tree_background = Some(AgentBackgroundStatus {
            work: AgentBackgroundWork { agents, terminals },
            pending_wake_events: 0,
            wake: AgentWakeState::On,
        });
        appearance.values_mut().status = Some(status.clone());
        appearance.values_mut().warnings = 0;
        assert_eq!(counts(&appearance), expected);
    }

    // Warnings come last, and alone they still show.
    status.tree_background = None;
    appearance.values_mut().status = Some(status.clone());
    appearance.values_mut().warnings = 3;
    assert_eq!(counts(&appearance), vec!["Warnings: 3 warnings"]);
    appearance.values_mut().warnings = 1;
    assert_eq!(counts(&appearance), vec!["Warnings: 1 warning"]);
}

#[test]
fn the_status_line_no_longer_carries_the_background_counts() {
    use hanafubuki_agent::AgentBackgroundStatus;
    let mut appearance = appearance(&["background-tasks", "model"], &[]);
    let mut status = status();
    status.tree_background = Some(AgentBackgroundStatus {
        work: hanafubuki_agent::AgentBackgroundWork {
            agents: 2,
            terminals: 1,
        },
        pending_wake_events: 0,
        wake: hanafubuki_agent::AgentWakeState::On,
    });
    appearance.values_mut().status = Some(status);
    let line = appearance.status_line().unwrap();
    assert_eq!(plain(&line), "Main agent · gpt-5");
}

fn preferences(status_line: &[&str], terminal_title: &[&str]) -> AgentTuiPreferences {
    AgentTuiPreferences {
        status_line: status_line.iter().map(|id| id.to_string()).collect(),
        terminal_title: terminal_title.iter().map(|id| id.to_string()).collect(),
        ..AgentTuiPreferences::default()
    }
}

fn goal(objective: &str) -> AgentGoal {
    serde_json::from_value(serde_json::json!({
        "objective": objective,
        "status": "active",
    }))
    .unwrap()
}

/// A session with every value known.
fn status() -> SessionStatus {
    SessionStatus {
        advisor: None,
        agent_label: "Main agent".to_string(),
        session_id: AgentSessionId::new(7),
        title: Some("Fix the build".to_string()),
        model: "gpt-5".to_string(),
        reasoning_effort: Some("high".to_string()),
        usage: Some(UsageSummary {
            input_tokens: 12_000,
            output_tokens: 3_400,
            context: Some((25_000, 100_000)),
            last_input_tokens: 12_000,
            cache_read_tokens: 9_000,
            cache_write_tokens: 500,
            cache_reported: true,
        }),
        task_progress: Some((2, 5)),
        permission_mode: Some(AgentPermissionMode::AutoReview),
        goal: Some(goal(
            "Ship the release with every check passing on all platforms",
        )),
        git_branch: Some("main".to_string()),
        compression: Some(AgentCompressionSummary {
            active_blocks: 3,
            tokens_compressed: 42_000,
        }),
        role: Some("explorer".to_string()),
        images_refused: None,
        tree_background: None,
        background: None,
    }
}

fn appearance(status_line: &[&str], terminal_title: &[&str]) -> Appearance {
    let (mut appearance, warnings) = Appearance::new(
        &preferences(status_line, terminal_title),
        "/work/project".to_string(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    appearance.values_mut().model = "gpt-5".to_string();
    appearance
}

fn plain(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

/// Each span as `text` with its foreground and dimming.
fn styled(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| {
            let dim = if span
                .style
                .add_modifier
                .contains(ratatui::style::Modifier::DIM)
            {
                "~"
            } else {
                ""
            };
            match span.style.fg {
                Some(color) => format!("[{}]{{{color}{dim}}}", span.content),
                None => format!("[{}]{dim}", span.content),
            }
        })
        .collect()
}

fn events() -> (AppEventSender, Receiver<AppEvent>) {
    let (sender, receiver) = channel();
    (AppEventSender::new(sender), receiver)
}

fn appearance_events(receiver: &Receiver<AppEvent>) -> Vec<AppearanceEvent> {
    receiver
        .try_iter()
        .filter_map(|event| match event {
            AppEvent::Appearance(event) => Some(event),
            _ => None,
        })
        .collect()
}

fn press(view: &mut impl BottomPaneView, code: KeyCode) {
    view.handle_key_event(KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn the_palette_view_saves_an_item_and_a_colour_it_offered() {
    let (tx, receiver) = events();
    let mut view = crate::appearance::palette::PaletteView::new(tx);
    // The first item, then the first colour: `model:black`.
    press(&mut view, KeyCode::Enter);
    press(&mut view, KeyCode::Enter);
    assert!(view.is_complete());
    assert_eq!(
        appearance_events(&receiver),
        [AppearanceEvent::StatusLine {
            items: None,
            colors: None,
            positions: None,
            overflow: None,
            palette: Some(vec!["model:black".to_string()]),
            save: true,
        }]
    );
}

#[test]
fn every_status_line_item_shows_the_sessions_value_snapshot() {
    let all: Vec<&str> = StatusLineItem::ALL.iter().map(|item| item.id()).collect();
    let mut appearance = appearance(&all, &[]);
    appearance.values_mut().status = Some(status());
    let line = appearance.status_line().unwrap();
    assert_snapshot!(plain(&line).replace(" · ", "\n"));
}

#[test]
fn the_status_line_takes_the_themes_colours_or_is_dimmed() {
    set_syntax_theme(resolve_theme_by_name("base16-ocean-dark", None).unwrap());
    let mut appearance = appearance(&["model-with-reasoning", "git-branch", "context-used"], &[]);
    appearance.values_mut().status = Some(status());
    assert_snapshot!(styled(&appearance.status_line().unwrap()));
    appearance.apply(AppearanceEvent::StatusLine {
        items: None,
        colors: Some(false),
        positions: None,
        overflow: None,
        palette: None,
        save: false,
    });
    assert_eq!(
        styled(&appearance.status_line().unwrap()),
        "[Main agent]~[ · ]~[gpt-5 high]~[ · ]~[main]~[ · ]~[Context 25% used]~"
    );
}

#[test]
fn items_with_no_value_yet_are_left_out() {
    let appearance = appearance(
        &[
            "session-title",
            "model",
            "git-branch",
            "current-dir",
            "goal",
            "compression",
        ],
        &[],
    );
    assert_eq!(
        plain(&appearance.status_line().unwrap()),
        "gpt-5 · /work/project"
    );
    let empty = Appearance::new(&preferences(&[], &[]), String::new()).0;
    assert_eq!(empty.status_line(), None);
}

#[test]
fn unknown_and_repeated_ids_are_left_out_with_a_warning() {
    let (appearance, warnings) = Appearance::new(
        &preferences(&["model", "no-such", "model"], &["activity", "rate-limit"]),
        "/work".to_string(),
    );
    assert_eq!(appearance.status_line_items(), ["model"]);
    assert_eq!(
        appearance.terminal_title_items(),
        [TerminalTitleItem::Activity]
    );
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].contains("tui.statusLine") && warnings[0].contains("no-such"));
    assert!(warnings[1].contains("tui.terminalTitle") && warnings[1].contains("rate-limit"));
}

#[test]
fn the_title_joins_its_items_with_the_spinner_spaced() {
    let mut appearance = appearance(
        &[],
        &[
            "activity",
            "session-title",
            "project-name",
            "run-state",
            "model",
        ],
    );
    appearance.values_mut().status = Some(status());
    let now = Instant::now();
    assert_eq!(
        appearance.terminal_title(now),
        "Fix the build | project | Ready | gpt-5"
    );
    assert!(!appearance.title_is_animated());
    appearance.values_mut().task_running = true;
    let title = appearance.terminal_title(now);
    let (spinner, rest) = title.split_once(' ').unwrap();
    assert!(SPINNER_FRAMES.contains(&spinner), "{title}");
    assert_eq!(rest, "Fix the build | project | Working | gpt-5");
    assert!(appearance.title_is_animated());
}

#[test]
fn a_previewed_title_shows_until_it_is_put_back_or_saved() {
    let mut appearance = appearance(&[], &["app-name"]);
    let now = Instant::now();
    appearance.apply(AppearanceEvent::PreviewTerminalTitle(Some(vec![
        TerminalTitleItem::Model,
    ])));
    assert_eq!(appearance.terminal_title(now), "gpt-5");
    appearance.apply(AppearanceEvent::PreviewTerminalTitle(None));
    assert_eq!(appearance.terminal_title(now), "hanafubuki-agent");
    appearance.apply(AppearanceEvent::TerminalTitle {
        items: Vec::new(),
        save: false,
    });
    assert_eq!(appearance.terminal_title(now), "");
}

#[test]
fn the_status_line_setup_saves_the_items_in_their_order_and_the_colours() {
    let (tx, receiver) = events();
    let appearance = appearance(&["model", "current-dir"], &[]);
    let mut view = setup::status_line_setup(&appearance, tx);
    // The items shown come first: `model` is turned off; `git-branch`, the
    // sixth, is turned on and moved up above `current-dir`.
    press(&mut view, KeyCode::Char(' '));
    for _ in 0..5 {
        press(&mut view, KeyCode::Down);
    }
    press(&mut view, KeyCode::Char(' '));
    for _ in 0..4 {
        press(&mut view, KeyCode::Left);
    }
    press(&mut view, KeyCode::Enter);
    assert_eq!(
        appearance_events(&receiver),
        [AppearanceEvent::StatusLine {
            items: Some(vec!["git-branch".into(), "current-dir".into()]),
            colors: Some(true),
            positions: Some(
                [
                    (
                        "git-branch".to_string(),
                        AgentStatusLinePlace {
                            row: 1,
                            right: false,
                        },
                    ),
                    (
                        "current-dir".to_string(),
                        AgentStatusLinePlace {
                            row: 1,
                            right: false,
                        },
                    ),
                ]
                .into_iter()
                .collect()
            ),
            overflow: Some(AgentStatusLineOverflow::WrapAll),
            palette: None,
            save: true,
        }]
    );
}

#[test]
fn the_status_line_setup_steps_an_items_place_and_saves_it() {
    let (tx, receiver) = events();
    let appearance = appearance(&["model"], &[]);
    let mut view = setup::status_line_setup(&appearance, tx);
    // `p` steps `model` through left-1, left-2, right-1, right-2.
    press(&mut view, KeyCode::Char('p'));
    press(&mut view, KeyCode::Enter);
    let saved = appearance_events(&receiver)
        .into_iter()
        .find(|event| matches!(event, AppearanceEvent::StatusLine { save: true, .. }))
        .expect("the setup saved");
    let AppearanceEvent::StatusLine { positions, .. } = saved else {
        unreachable!()
    };
    assert_eq!(
        positions.and_then(|positions| positions.get("model").copied()),
        Some(AgentStatusLinePlace {
            row: 2,
            right: false,
        })
    );
}

#[test]
fn the_setup_sets_a_side_and_a_row_with_one_key_each() {
    let saved_place = |keys: &[KeyCode]| {
        let (tx, receiver) = events();
        let appearance = appearance(&["model"], &[]);
        let mut view = setup::status_line_setup(&appearance, tx);
        for key in keys {
            press(&mut view, *key);
        }
        press(&mut view, KeyCode::Enter);
        let saved = appearance_events(&receiver)
            .into_iter()
            .find(|event| matches!(event, AppearanceEvent::StatusLine { save: true, .. }))
            .expect("the setup saved");
        let AppearanceEvent::StatusLine { positions, .. } = saved else {
            unreachable!()
        };
        positions.and_then(|positions| positions.get("model").copied())
    };

    // `r` alone moves it to the right of the row it is on; `2` alone moves
    // it to the second row of the side it is on.
    assert_eq!(
        saved_place(&[KeyCode::Char('r')]),
        Some(AgentStatusLinePlace {
            row: 1,
            right: true,
        })
    );
    assert_eq!(
        saved_place(&[KeyCode::Char('2')]),
        Some(AgentStatusLinePlace {
            row: 2,
            right: false,
        })
    );
    // Together they are the second row's right, in either order.
    for keys in [
        [KeyCode::Char('r'), KeyCode::Char('2')],
        [KeyCode::Char('2'), KeyCode::Char('r')],
    ] {
        assert_eq!(
            saved_place(&keys),
            Some(AgentStatusLinePlace {
                row: 2,
                right: true,
            })
        );
    }
    // `l` and `1` put it back on the first row's left.
    assert_eq!(
        saved_place(&[
            KeyCode::Char('r'),
            KeyCode::Char('2'),
            KeyCode::Char('l'),
            KeyCode::Char('1'),
        ]),
        Some(AgentStatusLinePlace {
            row: 1,
            right: false,
        })
    );
}

#[test]
fn the_title_setup_previews_in_the_terminal_and_esc_puts_it_back() {
    let (tx, receiver) = events();
    let appearance = appearance(&[], &["app-name"]);
    let mut view = setup::terminal_title_setup(&appearance, tx);
    press(&mut view, KeyCode::Down);
    press(&mut view, KeyCode::Char(' '));
    press(&mut view, KeyCode::Esc);
    assert_eq!(
        appearance_events(&receiver),
        [
            AppearanceEvent::PreviewTerminalTitle(Some(vec![
                TerminalTitleItem::AppName,
                TerminalTitleItem::ProjectName,
            ])),
            AppearanceEvent::PreviewTerminalTitle(None),
        ]
    );
}

#[test]
fn the_title_setup_saves_what_is_confirmed() {
    let (tx, receiver) = events();
    let appearance = appearance(&[], &["app-name"]);
    let mut view = setup::terminal_title_setup(&appearance, tx);
    press(&mut view, KeyCode::Char(' '));
    press(&mut view, KeyCode::Enter);
    assert_eq!(
        appearance_events(&receiver).last(),
        Some(&AppearanceEvent::TerminalTitle {
            items: Vec::new(),
            save: true,
        })
    );
}

#[test]
fn an_items_place_moves_it_between_the_rows_and_their_sides() {
    // A place travels in the item's own value, `id:place`.
    let prefs = preferences(&["model:left-1", "current-dir:right-2"], &[]);
    let (mut appearance, warnings) = Appearance::new(&prefs, "/work/project".to_string());
    assert!(warnings.is_empty(), "{warnings:?}");
    appearance.values_mut().model = "gpt-5".to_string();

    // `model` stays on the first row's left; `current-dir` asks for the
    // second row's right, which the footer draws.
    let first = appearance.status_line().unwrap();
    assert_eq!(plain(&first), "gpt-5");
    let rows = appearance.further_rows();
    assert!(rows[0].0.spans.is_empty());
    assert!(plain(rows[0].1.as_ref().unwrap()).contains("project"));
}

#[test]
fn a_place_that_is_not_a_side_and_a_row_is_ignored_with_a_warning() {
    let prefs = preferences(&["model:middle-3"], &[]);
    let (mut appearance, warnings) = Appearance::new(&prefs, "/work".to_string());
    appearance.values_mut().model = "gpt-5".to_string();
    // An entry whose place does not parse is ignored whole, and said so:
    // the id alone would silently drop the place the person asked for.
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("model:middle-3"), "{warnings:?}");
    // The item is gone from the line, which has nothing else to show.
    assert!(appearance.status_line().is_none());
}
