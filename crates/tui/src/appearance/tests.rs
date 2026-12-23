// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use std::sync::mpsc::{channel, Receiver};

use hanafubuki_agent::{AgentCompressionSummary, AgentGoal, AgentSessionId};
use insta::assert_snapshot;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;

use super::*;
use crate::agent_bridge::UsageSummary;
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::BottomPaneView;
use crate::render::highlight::{resolve_theme_by_name, set_syntax_theme};
use hanafubuki_agent_foundation::agent_settings::AgentPermissionMode;

#[test]
fn the_counts_are_items_with_their_value_or_nothing_and_a_click_target() {
    use crate::appearance::SideItem;
    use crate::bottom_pane::footer::FooterTarget;
    use hanafubuki_agent::{AgentBackgroundStatus, AgentBackgroundWork, AgentWakeState};
    let mut appearance = appearance(&["terminals", "agents", "warnings", "model"], &[]);
    let mut status = status();
    let right = |appearance: &Appearance| -> Vec<(String, Option<SideItem>)> {
        appearance.status_rows()[0]
            .left
            .iter()
            .filter(|piece| piece.target.is_some())
            .map(|piece| {
                let FooterTarget::Count(item) = piece.target.unwrap() else {
                    unreachable!()
                };
                (
                    piece.span.content[piece.target_from..].to_string(),
                    Some(item),
                )
            })
            .collect()
    };

    // Nothing at all: no count, and nothing to click.
    status.tree_background = None;
    appearance.values_mut().status = Some(status.clone());
    appearance.values_mut().warnings = 0;
    assert!(
        right(&appearance).is_empty(),
        "{:?}",
        appearance.status_line()
    );
    assert_eq!(
        plain(&appearance.status_line().unwrap()),
        "Main agent · gpt-5"
    );

    // Counts in the order the setting holds them, the zero ones left out.
    for (agents, terminals, warnings, expected) in [
        (0, 1, 0, vec![("1 terminal", SideItem::Terminals)]),
        (1, 0, 0, vec![("1 agent", SideItem::Agents)]),
        (
            2,
            1,
            3,
            vec![
                ("1 terminal", SideItem::Terminals),
                ("2 agents", SideItem::Agents),
                ("3 warnings", SideItem::Warnings),
            ],
        ),
    ] {
        status.tree_background = Some(AgentBackgroundStatus {
            work: AgentBackgroundWork { agents, terminals },
            pending_wake_events: 0,
            wake: AgentWakeState::On,
        });
        appearance.values_mut().status = Some(status.clone());
        appearance.values_mut().warnings = warnings;
        let shown: Vec<_> = right(&appearance)
            .into_iter()
            .map(|(text, item)| (text, item.unwrap()))
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(text, item)| (text.to_string(), item))
            .collect();
        assert_eq!(shown, expected);
    }

    // Warnings come last, and alone they still show.
    status.tree_background = None;
    appearance.values_mut().status = Some(status.clone());
    appearance.values_mut().warnings = 3;
    assert_eq!(
        right(&appearance),
        vec![("3 warnings".to_string(), Some(SideItem::Warnings))]
    );
    appearance.values_mut().warnings = 1;
    assert_eq!(
        right(&appearance),
        vec![("1 warning".to_string(), Some(SideItem::Warnings))]
    );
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
            last_output_tokens: 1_200,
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
    // The palette as it stands: `model` already has a colour, `goal` too;
    // saving `model` again keeps `goal`'s entry and replaces `model`'s.
    let mut view = crate::appearance::palette::PaletteView::new(
        tx,
        vec!["model:cyan".to_string(), "goal:@markup.heading".to_string()],
    );
    // The typed entry is first; `model` is the item after it, then the
    // colour after the typed entry: `model:black`.
    press(&mut view, KeyCode::Down);
    press(&mut view, KeyCode::Enter);
    press(&mut view, KeyCode::Down);
    press(&mut view, KeyCode::Enter);
    assert!(view.is_complete());
    assert_eq!(
        appearance_events(&receiver),
        [AppearanceEvent::StatusLine {
            items: None,
            colors: None,
            positions: None,
            overflow: None,
            palette: Some(vec![
                "goal:@markup.heading".to_string(),
                "model:black".to_string()
            ]),
            save: true,
        }]
    );
    // A scope is a colour too: it resolves against the theme in use.
    let parsed = crate::appearance::palette::parse(&["model:@entity.name.type".to_string()]);
    assert!(parsed.1.is_empty());
    assert_eq!(
        parsed.0.get("model"),
        Some(&crate::appearance::palette::PaletteColor::Scope(
            "entity.name.type".to_string()
        ))
    );
}

#[test]
fn every_status_line_item_shows_the_sessions_value_snapshot() {
    let all: Vec<&str> = StatusLineItem::ALL.iter().map(|item| item.id()).collect();
    let mut appearance = appearance(&all, &[]);
    appearance.values_mut().status = Some(status());
    appearance.values_mut().plan_mode = true;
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
        "[Main agent]~[ · gpt-5 high]~[ · main]~[ · Context 25% used]~"
    );
}

#[test]
fn items_with_no_value_yet_are_left_out() {
    let mut appearance = appearance(
        &[
            "session-title",
            "model",
            "git-branch",
            "current-dir",
            "goal",
            "compression",
            "plan",
        ],
        &[],
    );
    assert_eq!(
        plain(&appearance.status_line().unwrap()),
        "gpt-5 · /work/project"
    );
    appearance.values_mut().plan_mode = true;
    assert_eq!(
        plain(&appearance.status_line().unwrap()),
        "gpt-5 · /work/project · plan"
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
fn the_status_line_editor_saves_the_items_in_their_order() {
    let (tx, receiver) = events();
    let appearance = appearance(&["model", "current-dir"], &[]);
    let mut view = editor::StatusLineEditor::new(&appearance, tx);
    // The items shown come first: `model` is turned off; `git-branch`, the
    // eighth, is turned on and moved up above `current-dir`.
    press(&mut view, KeyCode::Char(' '));
    for _ in 0..7 {
        press(&mut view, KeyCode::Down);
    }
    press(&mut view, KeyCode::Char(' '));
    for _ in 0..6 {
        press(&mut view, KeyCode::Left);
    }
    press(&mut view, KeyCode::Enter);
    let events = appearance_events(&receiver);
    let AppearanceEvent::StatusLine {
        items,
        colors,
        positions,
        overflow,
        palette,
        save,
    } = events.last().unwrap()
    else {
        panic!("{events:?}");
    };
    assert_eq!(
        items.as_deref(),
        Some(["git-branch".to_string(), "current-dir".to_string()].as_slice())
    );
    assert_eq!(colors, &Some(true));
    let positions = positions.as_ref().unwrap();
    assert_eq!(
        positions.get("git-branch"),
        Some(&AgentStatusLinePlace {
            row: 1,
            right: false
        })
    );
    assert_eq!(
        positions.get("current-dir"),
        Some(&AgentStatusLinePlace {
            row: 1,
            right: false
        })
    );
    assert_eq!(overflow, &Some(AgentStatusLineOverflow::WrapAll));
    assert_eq!(palette, &Some(vec![]));
    assert!(save);
}

#[test]
fn the_status_line_setup_steps_an_items_place_and_saves_it() {
    let (tx, receiver) = events();
    let appearance = appearance(&["model"], &[]);
    let mut view = editor::StatusLineEditor::new(&appearance, tx);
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
        let mut view = editor::StatusLineEditor::new(&appearance, tx);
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
    let rows = appearance.status_rows();
    assert!(rows[1].left.is_empty());
    let right = rows[1].right.as_ref().unwrap();
    assert!(plain(&pieces_line(right)).contains("project"));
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

#[test]
fn the_editor_colours_an_item_from_the_list_and_takes_it_back() {
    let (tx, receiver) = events();
    let appearance = appearance(&["model"], &[]);
    let mut view = editor::StatusLineEditor::new(&appearance, tx);
    // `model` is the first row. `c` opens the palette: the colour after the
    // typed entry, `black`, is chosen from it.
    press(&mut view, KeyCode::Char('c'));
    press(&mut view, KeyCode::Down);
    press(&mut view, KeyCode::Enter);
    press(&mut view, KeyCode::Enter);
    let saved = appearance_events(&receiver);
    let AppearanceEvent::StatusLine { palette, .. } = saved.last().unwrap() else {
        panic!("{saved:?}");
    };
    assert_eq!(palette, &Some(vec!["model:black".to_string()]));

    // `0` gives it back the theme's colour: no entry stays.
    let (tx, receiver) = events();
    let mut view = editor::StatusLineEditor::new(&appearance, tx);
    press(&mut view, KeyCode::Char('c'));
    press(&mut view, KeyCode::Down);
    press(&mut view, KeyCode::Enter);
    press(&mut view, KeyCode::Enter);
    press(&mut view, KeyCode::Char('0'));
    press(&mut view, KeyCode::Enter);
    let saved = appearance_events(&receiver);
    let AppearanceEvent::StatusLine { palette, .. } = saved.last().unwrap() else {
        panic!("{saved:?}");
    };
    assert_eq!(palette, &Some(vec![]));
}

#[test]
fn the_editor_cycles_the_overflow_rule_and_the_colour_switch() {
    let (tx, receiver) = events();
    let appearance = appearance(&["model"], &[]);
    let mut view = editor::StatusLineEditor::new(&appearance, tx);
    // `o` cycles wrap-all → wrap-left → truncate → wrap-all.
    press(&mut view, KeyCode::Char('o'));
    press(&mut view, KeyCode::Char('o'));
    press(&mut view, KeyCode::Char('o'));
    press(&mut view, KeyCode::Enter);
    let saved = appearance_events(&receiver).pop().unwrap();
    let AppearanceEvent::StatusLine { overflow, .. } = saved else {
        panic!();
    };
    assert_eq!(overflow, Some(AgentStatusLineOverflow::WrapAll));
}

#[test]
fn the_token_speed_item_is_off_by_default_and_shows_the_measured_speed() {
    let default = AgentTuiPreferences::default();
    assert!(
        !default.status_line.iter().any(|item| item == "token-speed"),
        "the item is off by default: {:?}",
        default.status_line
    );
    let mut appearance = appearance(&["token-speed"], &[]);
    // No response has finished: the item is left out.
    assert!(appearance.status_line().is_none());
    appearance.values_mut().token_speed = Some(42.0);
    assert_eq!(plain(&appearance.status_line().unwrap()), "42.0 tok/s");
    appearance.values_mut().token_speed = Some(1234.56);
    assert_eq!(plain(&appearance.status_line().unwrap()), "1234.6 tok/s");
}

/// The palette view's rows at `width`x`height`, and whether any cell was
/// painted with a background.
fn drawn_palette(view: &palette::PaletteView, width: u16, height: u16) -> (Vec<String>, bool) {
    use crate::render::renderable::Renderable;
    use ratatui::buffer::Buffer;
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let lines = (0..height)
        .map(|row| {
            (0..width)
                .map(|column| buf[(column, row)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    let painted = buf
        .content()
        .iter()
        .any(|cell| cell.bg != ratatui::style::Color::Reset);
    (lines, painted)
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

/// The pointer event as the chat widget routes it: the key a view draws
/// from it goes back into the view.
fn point_palette(view: &mut palette::PaletteView, kind: MouseEventKind, column: u16, row: u16) {
    if let Some(key) = view.pointer_event(mouse(kind, column, row)) {
        view.handle_key_event(key);
    }
}

#[test]
fn the_palette_view_keeps_the_composers_background() {
    let view = palette::PaletteView::new(events().0, vec![]);
    let (_, painted) = drawn_palette(&view, 60, 14);
    assert!(!painted);
}

#[test]
fn the_wheel_over_the_palette_item_list_moves_its_selection() {
    let (tx, receiver) = events();
    let mut view = palette::PaletteView::new(tx, vec![]);
    let (lines, _) = drawn_palette(&view, 60, 14);
    let row = lines
        .iter()
        .position(|line| line.contains("Type an id…"))
        .expect("the typed entry is drawn") as u16;
    // The typed entry is first; two wheel steps down reach `model-with-reasoning`,
    // whose Enter saves a colour for it.
    for _ in 0..2 {
        point_palette(&mut view, MouseEventKind::ScrollDown, 4, row);
    }
    view.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let (lines, _) = drawn_palette(&view, 100, 14);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Which colour for model-with-reasoning?")),
        "the colours of the item chosen: {lines:?}"
    );
    // The first colour after the typed entry is `black`.
    view.handle_key_event(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    view.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        appearance_events(&receiver)
            .iter()
            .find_map(|event| match event {
                AppearanceEvent::StatusLine { palette, .. } => palette.as_ref(),
                _ => None,
            }),
        Some(&vec!["model-with-reasoning:black".to_string()])
    );
}

#[test]
fn a_click_on_a_palette_item_opens_its_colours() {
    let (tx, _receiver) = events();
    let mut view = palette::PaletteView::new(tx, vec![]);
    let (lines, _) = drawn_palette(&view, 60, 14);
    let row = lines
        .iter()
        .position(|line| line.contains("model-with-reasoning"))
        .expect("the item is drawn") as u16;
    point_palette(
        &mut view,
        MouseEventKind::Down(ratatui::crossterm::event::MouseButton::Left),
        4,
        row,
    );
    point_palette(
        &mut view,
        MouseEventKind::Up(ratatui::crossterm::event::MouseButton::Left),
        4,
        row,
    );
    let (lines, _) = drawn_palette(&view, 100, 14);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Which colour for model-with-reasoning?")),
        "a click opens the item's colours: {lines:?}"
    );
}

#[test]
fn the_titles_picker_keeps_the_composers_background() {
    use crate::render::renderable::Renderable;
    use ratatui::buffer::Buffer;
    let appearance = appearance(&[], &["app-name"]);
    let picker = setup::terminal_title_setup(&appearance, events().0);
    let area = Rect::new(0, 0, 60, picker.desired_height(60));
    let mut buf = Buffer::empty(area);
    picker.render(area, &mut buf);
    assert!(buf
        .content()
        .iter()
        .all(|cell| cell.bg == ratatui::style::Color::Reset));
}
