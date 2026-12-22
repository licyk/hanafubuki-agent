// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use super::*;
use crate::app_event::AppEvent;
use insta::assert_snapshot;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use std::sync::mpsc::channel as unbounded_channel;

fn make_selection_view(subtitle: Option<&str>) -> ListSelectionView {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = vec![
        SelectionItem {
            name: "Read Only".to_string(),
            description: Some("Codex can read files".to_string()),
            is_current: true,
            dismiss_on_select: true,
            ..Default::default()
        },
        SelectionItem {
            name: "Full Access".to_string(),
            description: Some("Codex can edit files".to_string()),
            is_current: false,
            dismiss_on_select: true,
            ..Default::default()
        },
    ];
    ListSelectionView::new(
        SelectionViewParams {
            title: Some("Select Approval Mode".to_string()),
            subtitle: subtitle.map(str::to_string),
            footer_hint: Some(standard_popup_hint_line()),
            items,
            ..Default::default()
        },
        tx,
    )
}

fn render_lines(view: &ListSelectionView) -> String {
    render_lines_with_width(view, 48)
}

fn render_lines_with_width(view: &ListSelectionView, width: u16) -> String {
    let height = view.desired_height(width);
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);

    let lines: Vec<String> = (0..area.height)
        .map(|row| {
            let mut line = String::new();
            for col in 0..area.width {
                let symbol = buf[(area.x + col, area.y + row)].symbol();
                if symbol.is_empty() {
                    line.push(' ');
                } else {
                    line.push_str(symbol);
                }
            }
            line.trim_end().to_string()
        })
        .collect();
    lines.join("\n")
}

#[test]
fn renders_blank_line_between_title_and_items_without_subtitle() {
    let view = make_selection_view(None);
    assert_snapshot!(
        "list_selection_spacing_without_subtitle",
        render_lines(&view)
    );
}

#[test]
fn a_short_picker_uses_the_last_header_row_for_content() {
    let mut view = make_selection_view(None);
    view.header = Box::new(ratatui::widgets::Paragraph::new(
        "Heading\nFirst note\nSecond note\nLast note",
    ));
    let area = Rect::new(0, 0, 62, view.desired_height(62) - 2);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let text = area
        .positions()
        .map(|p| buf[p].symbol())
        .collect::<String>();
    assert!(
        text.contains("Heading") && text.contains("First note"),
        "{text}"
    );
    assert!(
        text.contains("Read Only") && text.contains("esc back"),
        "{text}"
    );
    assert!(!text.contains("view all"), "{text}");
}

#[test]
fn renders_blank_line_between_subtitle_and_items() {
    let view = make_selection_view(Some("Switch between Codex approval presets"));
    assert_snapshot!("list_selection_spacing_with_subtitle", render_lines(&view));
}

#[test]
fn snapshot_footer_note_wraps() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = vec![SelectionItem {
        name: "Read Only".to_string(),
        description: Some("Codex can read files".to_string()),
        is_current: true,
        dismiss_on_select: true,
        ..Default::default()
    }];
    let footer_note = Line::from(vec![
        "Note: ".dim(),
        "Use /setup-elevated-sandbox".cyan(),
        " to allow network access.".dim(),
    ]);
    let view = ListSelectionView::new(
        SelectionViewParams {
            title: Some("Select Approval Mode".to_string()),
            footer_note: Some(footer_note),
            footer_hint: Some(standard_popup_hint_line()),
            items,
            ..Default::default()
        },
        tx,
    );
    assert_snapshot!(
        "list_selection_footer_note_wraps",
        render_lines_with_width(&view, 40)
    );
}

#[test]
fn wraps_long_option_without_overflowing_columns() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = vec![
        SelectionItem {
            name: "Yes, proceed".to_string(),
            dismiss_on_select: true,
            ..Default::default()
        },
        SelectionItem {
            name: "Yes, and don't ask again for commands that start with `python -mpre_commit run --files eslint-plugin/no-mixed-const-enum-exports.js`".to_string(),
            dismiss_on_select: true,
            ..Default::default()
        },
    ];
    let view = ListSelectionView::new(
        SelectionViewParams {
            title: Some("Approval".to_string()),
            items,
            ..Default::default()
        },
        tx,
    );

    let rendered = render_lines_with_width(&view, 60);
    let command_line = rendered
        .lines()
        .find(|line| line.contains("python -mpre_commit run"))
        .expect("rendered lines should include wrapped command");
    assert!(
        command_line.starts_with("     `python -mpre_commit run"),
        "wrapped command line should align under the numbered prefix:\n{rendered}"
    );
    assert!(
        rendered.contains("eslint-plugin/no-") && rendered.contains("mixed-const-enum-exports.js"),
        "long command should not be truncated even when wrapped:\n{rendered}"
    );
}

#[test]
fn a_name_too_wide_for_a_description_column_has_its_description_under_it() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let name =
        "Run PowerShell command in C:\\Users\\someone\\AppData\\Local\\Temp\\project: echo denied";
    let view = ListSelectionView::new(
        SelectionViewParams {
            title: Some("Denials".to_string()),
            items: vec![SelectionItem {
                name: name.to_string(),
                description: Some("The user did not ask for this command.".to_string()),
                dismiss_on_select: true,
                ..Default::default()
            }],
            is_searchable: true,
            ..Default::default()
        },
        tx,
    );

    let rendered = render_lines_with_width(&view, 60);
    let unwrapped: String = rendered.split_whitespace().collect();
    let whole_name: String = name.split_whitespace().collect();
    assert!(unwrapped.contains(&whole_name), "{rendered}");
    assert!(
        rendered.contains("    The user did not ask for this command."),
        "{rendered}"
    );
}

#[test]
fn width_changes_do_not_hide_rows() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = vec![
        SelectionItem {
            name: "gpt-5.1-codex".to_string(),
            description: Some(
                "Optimized for Codex. Balance of reasoning quality and coding ability.".to_string(),
            ),
            is_current: true,
            dismiss_on_select: true,
            ..Default::default()
        },
        SelectionItem {
            name: "gpt-5.1-codex-mini".to_string(),
            description: Some(
                "Optimized for Codex. Cheaper, faster, but less capable.".to_string(),
            ),
            dismiss_on_select: true,
            ..Default::default()
        },
        SelectionItem {
            name: "gpt-4.1-codex".to_string(),
            description: Some(
                "Legacy model. Use when you need compatibility with older automations.".to_string(),
            ),
            dismiss_on_select: true,
            ..Default::default()
        },
    ];
    let view = ListSelectionView::new(
        SelectionViewParams {
            title: Some("Select Model and Effort".to_string()),
            items,
            ..Default::default()
        },
        tx,
    );
    let mut missing: Vec<u16> = Vec::new();
    for width in 60..=90 {
        let rendered = render_lines_with_width(&view, width);
        if !rendered.contains("3.") {
            missing.push(width);
        }
    }
    assert!(
        missing.is_empty(),
        "third option missing at widths {missing:?}"
    );
}

#[test]
fn narrow_width_keeps_all_rows_visible() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let desc = "x".repeat(10);
    let items: Vec<SelectionItem> = (1..=3)
        .map(|idx| SelectionItem {
            name: format!("Item {idx}"),
            description: Some(desc.clone()),
            dismiss_on_select: true,
            ..Default::default()
        })
        .collect();
    let view = ListSelectionView::new(
        SelectionViewParams {
            title: Some("Debug".to_string()),
            items,
            ..Default::default()
        },
        tx,
    );
    let rendered = render_lines_with_width(&view, 24);
    assert!(
        rendered.contains("3."),
        "third option missing for width 24:\n{rendered}"
    );
}

#[test]
fn snapshot_model_picker_width_80() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = vec![
        SelectionItem {
            name: "gpt-5.1-codex".to_string(),
            description: Some(
                "Optimized for Codex. Balance of reasoning quality and coding ability.".to_string(),
            ),
            is_current: true,
            dismiss_on_select: true,
            ..Default::default()
        },
        SelectionItem {
            name: "gpt-5.1-codex-mini".to_string(),
            description: Some(
                "Optimized for Codex. Cheaper, faster, but less capable.".to_string(),
            ),
            dismiss_on_select: true,
            ..Default::default()
        },
        SelectionItem {
            name: "gpt-4.1-codex".to_string(),
            description: Some(
                "Legacy model. Use when you need compatibility with older automations.".to_string(),
            ),
            dismiss_on_select: true,
            ..Default::default()
        },
    ];
    let view = ListSelectionView::new(
        SelectionViewParams {
            title: Some("Select Model and Effort".to_string()),
            items,
            ..Default::default()
        },
        tx,
    );
    assert_snapshot!(
        "list_selection_model_picker_width_80",
        render_lines_with_width(&view, 80)
    );
}

#[test]
fn snapshot_narrow_width_preserves_third_option() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let desc = "x".repeat(10);
    let items: Vec<SelectionItem> = (1..=3)
        .map(|idx| SelectionItem {
            name: format!("Item {idx}"),
            description: Some(desc.clone()),
            dismiss_on_select: true,
            ..Default::default()
        })
        .collect();
    let view = ListSelectionView::new(
        SelectionViewParams {
            title: Some("Debug".to_string()),
            items,
            ..Default::default()
        },
        tx,
    );
    assert_snapshot!(
        "list_selection_narrow_width_preserves_rows",
        render_lines_with_width(&view, 24)
    );
}

/// Rows with facts as a model list has them: a long name, a short one, and
/// a row without facts (a Provider still listing).
fn facts_view() -> ListSelectionView {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let row = |name: &str, provider: &str, columns: &str, stacked: &str| SelectionItem {
        name: name.to_string(),
        description: Some(provider.to_string()),
        search_value: Some(name.to_string()),
        facts: Some(RowFacts {
            columns: columns.to_string(),
            stacked: stacked.to_string(),
        }),
        ..Default::default()
    };
    let items = vec![
        SelectionItem {
            is_current: true,
            ..row(
                "claude-sonnet-4-5",
                "Anthropic",
                "   200K  yes       yes   ",
                "context 200K · thinking yes · vision yes",
            )
        },
        row(
            "meta-llama/llama-3.1-405b-instruct:free",
            "OpenRouter",
            "   131K  no        no    ",
            "context 131K · thinking no · vision no",
        ),
        SelectionItem {
            name: "Team gateway".to_string(),
            description: Some("listing…".to_string()),
            is_disabled: true,
            ..Default::default()
        },
    ];
    ListSelectionView::new(
        SelectionViewParams {
            title: Some("Select Model".to_string()),
            items,
            is_searchable: true,
            facts_header: Some([
                "Model".into(),
                "Provider".into(),
                "Context  Thinking  Vision".into(),
            ]),
            ..Default::default()
        },
        tx,
    )
}

#[test]
fn rows_with_facts_have_them_in_columns_under_a_header_or_under_their_names() {
    let view = facts_view();
    let rendered = [100, 80, 50]
        .map(|width| format!("--- {width} ---\n{}", render_lines_with_width(&view, width)))
        .join("\n");
    let rendered = rendered
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    assert_snapshot!("list_selection_rows_with_facts", rendered);
}

#[test]
fn no_width_hides_a_row_or_its_facts() {
    let view = facts_view();
    for width in 30..=120 {
        let rendered = render_lines_with_width(&view, width);
        for fact in ["200K", "131K", "listing…"] {
            assert!(rendered.contains(fact), "{fact} at {width}:\n{rendered}");
        }
        let header = rendered.contains("Context  Thinking  Vision");
        let columns = rendered.contains("200K  yes       yes");
        assert_eq!(header, columns, "a header only over columns, at {width}");
    }
}

#[test]
fn model_and_provider_headers_align_with_their_columns() {
    let mut view = facts_view();
    for width in [80, 100, 140] {
        let rendered = render_lines_with_width(&view, width);
        let header = rendered
            .lines()
            .find(|line| line.contains("Context  Thinking"))
            .unwrap();
        let model = rendered
            .lines()
            .find(|line| line.contains("meta-llama/"))
            .unwrap();
        let column = |line: &str, label: &str| line[..line.find(label).unwrap()].width();
        assert_eq!(column(header, "Model"), column(model, "meta-llama/"));
        assert_eq!(
            column(header, "Provider") + "Provider".width(),
            column(model, "OpenRouter") + "OpenRouter".width()
        );
    }
    for item in &mut view.items {
        if item.facts.is_some() {
            item.description = Some("X".into());
        }
    }
    assert!(render_lines_with_width(&view, 100).contains("Provider"));
}

#[test]
fn replaced_items_keep_the_search_the_selected_row_and_its_line() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = |names: &[String]| -> Vec<SelectionItem> {
        names
            .iter()
            .map(|name| SelectionItem {
                name: name.clone(),
                search_value: Some(name.clone()),
                ..Default::default()
            })
            .collect()
    };
    let names: Vec<String> = (0..20).map(|n| format!("model-{n:02}")).collect();
    let mut view = ListSelectionView::new(
        SelectionViewParams {
            items: items(&names),
            is_searchable: true,
            ..Default::default()
        },
        tx,
    );
    // Scrolled, the selected row mid-list.
    for _ in 0..12 {
        view.handle_key_event(KeyEvent::from(KeyCode::Down));
    }
    for _ in 0..3 {
        view.handle_key_event(KeyEvent::from(KeyCode::Up));
    }
    let line = |view: &ListSelectionView| view.state.selected_idx.unwrap() - view.state.scroll_top;
    assert_eq!(view.selected_index(), Some(9));
    let before = line(&view);
    assert!(view.state.scroll_top > 0 && before < 7, "{before}");

    // Five rows inserted above: the same row, on the same line.
    let mut more: Vec<String> = (0..5).map(|n| format!("first-{n}")).collect();
    more.extend(names.iter().cloned());
    view.replace_items(items(&more), Some(14));
    assert_eq!(view.selected_index(), Some(14));
    assert_eq!(line(&view), before);

    // A search is kept and applied to the new rows.
    for c in "model-1".chars() {
        view.handle_key_event(KeyEvent::from(KeyCode::Char(c)));
    }
    let selected = view.selected_index();
    more.insert(0, "model-1x".to_string());
    view.replace_items(items(&more), selected.map(|index| index + 1));
    assert_eq!(view.search_query, "model-1");
    assert_eq!(view.selected_index(), selected.map(|index| index + 1));
    assert_eq!(view.visible_len(), 11, "model-1x and model-10 to model-19");
}

/// A searchable model list of `count` rows, as `/model` shows one.
fn long_list(count: usize) -> ListSelectionView {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = (0..count)
        .map(|n| {
            let name = format!("model-{n:02}");
            SelectionItem {
                search_value: Some(name.clone()),
                name,
                ..Default::default()
            }
        })
        .collect();
    ListSelectionView::new(
        SelectionViewParams {
            items,
            is_searchable: true,
            ..Default::default()
        },
        tx,
    )
}

#[test]
fn page_keys_move_by_the_rows_one_screen_shows() {
    // 20 rows: one screen is MAX_POPUP_ROWS of them.
    let mut view = long_list(20);
    let page = MAX_POPUP_ROWS as isize;
    assert_eq!(view.selected_index(), Some(0));

    view.handle_key_event(KeyEvent::from(KeyCode::PageDown));
    assert_eq!(view.selected_index(), Some(page as usize));
    assert_eq!(view.state.scroll_top, 1, "the window follows the selection");

    view.handle_key_event(KeyEvent::from(KeyCode::PageUp));
    assert_eq!(view.selected_index(), Some(0));
    assert_eq!(view.state.scroll_top, 0);

    // The ends stop the page rather than wrapping around it.
    view.handle_key_event(KeyEvent::from(KeyCode::PageUp));
    assert_eq!(view.selected_index(), Some(0));
    for _ in 0..4 {
        view.handle_key_event(KeyEvent::from(KeyCode::PageDown));
    }
    assert_eq!(view.selected_index(), Some(19));
}

#[test]
fn a_page_steps_over_the_rows_a_search_left() {
    let mut view = long_list(20);
    for c in "model-1".chars() {
        view.handle_key_event(KeyEvent::from(KeyCode::Char(c)));
    }
    assert_eq!(view.visible_len(), 10, "model-10 to model-19");
    assert_eq!(view.selected_index(), Some(10));

    // The key types no text into the search, and steps over the rows left.
    view.handle_key_event(KeyEvent::from(KeyCode::PageDown));
    assert_eq!(view.search_query, "model-1");
    assert_eq!(view.selected_index(), Some(18));
    view.handle_key_event(KeyEvent::from(KeyCode::PageDown));
    assert_eq!(view.selected_index(), Some(19), "the list's last row");
    view.handle_key_event(KeyEvent::from(KeyCode::PageUp));
    assert_eq!(view.selected_index(), Some(11), "up a page, not around");
}

#[test]
fn a_page_steps_over_the_rows_that_cannot_be_selected() {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = (0..20)
        .map(|n| SelectionItem {
            name: format!("row-{n:02}"),
            is_disabled: (7..10).contains(&n),
            ..Default::default()
        })
        .collect();
    let mut view = ListSelectionView::new(
        SelectionViewParams {
            items,
            ..Default::default()
        },
        tx,
    );

    // The first page ends on a disabled row, so it steps to the next one.
    view.handle_key_event(KeyEvent::from(KeyCode::PageDown));
    assert_eq!(view.selected_index(), Some(10));
    view.handle_key_event(KeyEvent::from(KeyCode::PageUp));
    assert_eq!(view.selected_index(), Some(2));
}

/// Codex's standard popup hint, which the tests' views carry.
fn standard_popup_hint_line() -> String {
    "enter confirm · esc back".into()
}

#[test]
fn only_an_enabled_row_present_at_both_ends_of_a_click_can_be_chosen() {
    use ratatui::crossterm::event::{
        MouseButton::Left,
        MouseEvent,
        MouseEventKind::{Down, Drag, Up},
    };
    let mut view = make_selection_view(None);
    let mouse = |kind, area: Rect| MouseEvent {
        kind,
        column: area.x,
        row: area.y,
        modifiers: ratatui::crossterm::event::KeyModifiers::NONE,
    };
    let targets = |view: &ListSelectionView| {
        render_lines(view);
        view.state
            .hits
            .borrow()
            .iter()
            .filter_map(|(area, row)| row.map(|_| *area))
            .collect::<Vec<_>>()
    };
    let rows = targets(&view);
    assert_eq!(rows.len(), 2);
    let down = mouse(Down(Left), rows[1]);
    let up = mouse(Up(Left), rows[1]);
    assert_eq!(view.pointer_key(down), None);
    assert_eq!(view.pointer_key(mouse(Up(Left), rows[0])), None);
    assert_eq!(view.pointer_key(down), None);
    assert_eq!(view.pointer_key(mouse(Drag(Left), rows[0])), None);
    assert_eq!(view.pointer_key(up), None);
    assert_eq!(view.state.selected_idx, Some(0));
    assert_eq!(view.pointer_key(down), None);
    let mut items = std::mem::take(&mut view.items);
    items.reverse();
    items[0].disabled_reason = Some("Unavailable".into());
    view.replace_items(items, Some(1));
    let enabled = targets(&view);
    assert_eq!(enabled.len(), 1);
    let on = mouse(Up(Left), enabled[0]);
    assert_eq!(view.pointer_key(on), None);
    assert_eq!(view.pointer_key(mouse(Down(Left), enabled[0])), None);
    assert_eq!(view.pointer_key(on), Some(KeyCode::Enter));
    assert_eq!(view.pointer_key(on), None);
    view.render(Rect::default(), &mut Buffer::empty(Rect::default()));
    let mut gone = Vec::new();
    view.hover_targets(&mut gone);
    assert!(gone.is_empty());
}

#[test]
fn a_short_view_keeps_the_selection_even_when_one_description_would_fill_it() {
    let mut view = make_selection_view(None);
    view.items[0].description = Some("一段很长的说明 ".repeat(30));
    view.handle_key_event(KeyCode::Down.into());
    for (width, height) in [(18, 5), (32, 7), (40, 4), (15, 2), (16, 1), (1, 1), (0, 1)] {
        let area = Rect::new(8, 3, width, height);
        let mut buf = Buffer::empty(area);
        view.render(area, &mut buf);
        let mut rows = Vec::new();
        view.hover_targets(&mut rows);
        if width == 0 {
            assert!(rows.is_empty());
            continue;
        }
        let target = rows.last().expect("selection is visible");
        assert_eq!(target.intersection(area), *target);
        assert_eq!(view.state.hits.borrow().last().unwrap().1, Some(1));
        if height > 1 {
            let footer = area
                .rows()
                .next_back()
                .unwrap()
                .positions()
                .map(|p| buf[p].symbol())
                .collect::<String>();
            assert!(footer.contains("esc back"), "{width} x {height}: {footer}");
        }
    }
}

#[test]
fn labels_activate_the_current_choice_only_if_it_survives_the_press() {
    use ratatui::crossterm::event::{MouseButton::Left, MouseEvent, MouseEventKind::*};
    let mut view = make_selection_view(None);
    let mut hits = vec![];
    render_lines(&view);
    view.state.controls.hover_targets(&mut hits);
    assert_eq!(hits.len(), 2);
    let event = |kind, rect: Rect| MouseEvent {
        kind,
        column: rect.right() - 1,
        row: rect.y,
        modifiers: ratatui::crossterm::event::KeyModifiers::NONE,
    };
    let down = event(Down(Left), hits[0]);
    let up = event(Up(Left), hits[0]);
    assert_eq!(view.pointer_key(down), None);
    let mut new = std::mem::take(&mut view.items);
    new.reverse();
    view.replace_items(new, Some(1));
    render_lines(&view);
    assert_eq!(view.pointer_key(up), None);
    assert_eq!(view.pointer_key(down), None);
    assert_eq!(view.pointer_key(up), Some(KeyCode::Enter));
    assert_eq!(view.pointer_key(up), None);
    assert_eq!(view.pointer_key(event(Down(Left), hits[1])), None);
    assert_eq!(
        view.pointer_key(event(Up(Left), hits[1])),
        Some(KeyCode::Esc)
    );
}

/// A page of the settings center (`plain_surface`) draws every row the
/// screen holds, is not capped at the popup's rows and paints no menu
/// surface behind its content.
fn plain_page(count: usize) -> ListSelectionView {
    let (tx_raw, _rx) = unbounded_channel::<AppEvent>();
    let tx = AppEventSender::new(tx_raw);
    let items = (0..count)
        .map(|n| SelectionItem {
            name: format!("action-{n:02}"),
            ..Default::default()
        })
        .collect();
    ListSelectionView::new(
        SelectionViewParams {
            title: Some("Keymap".to_string()),
            items,
            is_searchable: true,
            plain_surface: true,
            ..Default::default()
        },
        tx,
    )
}

#[test]
fn a_plain_surface_page_is_as_tall_as_its_rows_and_paints_no_menu_background() {
    let count = 20;
    let view = plain_page(count);
    let height = view.desired_height(60);
    assert!(
        height >= count as u16,
        "every row is measured, not capped at the popup's {MAX_POPUP_ROWS}: {height}"
    );
    // A popup of the same rows keeps the popup's row limit.
    let popup = long_list(count);
    assert!(popup.desired_height(60) < height);

    let area = Rect::new(0, 0, 60, height);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let surface = crate::style::user_message_style();
    assert!(
        buf.content.iter().all(|cell| cell.style().bg != surface.bg),
        "a plain page paints the menu surface nowhere"
    );
    let lines = render_lines_with_width(&view, 60);
    assert!(lines.contains("action-19"), "{lines}");

    // The rows the screen cannot show are reached with the wheel and PgDn.
    let mut view = plain_page(count);
    view.handle_key_event(KeyEvent::from(KeyCode::PageDown));
    assert_eq!(view.selected_index(), Some(MAX_POPUP_ROWS));
    assert_eq!(view.state.scroll_top, 1);
}
