// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use std::sync::mpsc::{channel, Receiver};

use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use super::*;

fn picker(current: &str) -> (ThemePicker, Receiver<AppEvent>) {
    let (sender, receiver) = channel();
    set_syntax_theme(resolve_theme_by_name(current, None).unwrap());
    (
        ThemePicker::new(Some(current), AppEventSender::new(sender)),
        receiver,
    )
}

fn press(picker: &mut ThemePicker, code: KeyCode) {
    picker.handle_key_event(KeyEvent::new(code, KeyModifiers::NONE));
}

fn active_theme() -> Option<String> {
    current_syntax_theme().name
}

fn theme_named(name: &str) -> Option<String> {
    resolve_theme_by_name(name, None).unwrap().name
}

fn saved(receiver: &Receiver<AppEvent>) -> Vec<AppearanceEvent> {
    receiver
        .try_iter()
        .filter_map(|event| match event {
            AppEvent::Appearance(event) => Some(event),
            _ => None,
        })
        .collect()
}

#[test]
fn moving_previews_the_highlighted_theme_and_esc_puts_the_first_back() {
    let (mut picker, receiver) = picker("dracula");
    assert_eq!(active_theme(), theme_named("dracula"));
    // The themes are sorted: after `dracula` comes `github`.
    press(&mut picker, KeyCode::Down);
    assert_eq!(active_theme(), theme_named("github"));
    press(&mut picker, KeyCode::Down);
    assert_eq!(active_theme(), theme_named("gruvbox-dark"));
    press(&mut picker, KeyCode::Esc);
    assert!(picker.is_complete());
    assert_eq!(active_theme(), theme_named("dracula"));
    assert!(saved(&receiver).is_empty());
}

#[test]
fn ctrl_c_puts_the_first_theme_back_too() {
    let (mut picker, _receiver) = picker("nord");
    press(&mut picker, KeyCode::Up);
    assert_ne!(active_theme(), theme_named("nord"));
    assert_eq!(picker.on_ctrl_c(), CancellationEvent::Handled);
    assert!(picker.is_complete());
    assert_eq!(active_theme(), theme_named("nord"));
}

#[test]
fn enter_keeps_the_previewed_theme_and_saves_it() {
    let (mut picker, receiver) = picker("ansi");
    // Typing filters the list; the match is previewed.
    for character in "zenburn".chars() {
        press(&mut picker, KeyCode::Char(character));
    }
    assert_eq!(active_theme(), theme_named("zenburn"));
    press(&mut picker, KeyCode::Enter);
    assert!(picker.is_complete());
    assert_eq!(active_theme(), theme_named("zenburn"));
    assert_eq!(
        saved(&receiver),
        [AppearanceEvent::ThemeSaved("zenburn".to_string())]
    );
}

#[test]
fn the_sample_is_beside_the_list_when_wide_and_under_it_when_narrow() {
    let (picker, _receiver) = picker("base16-ocean-dark");
    for width in [48, 120] {
        let height = picker.desired_height(width);
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        let rows: Vec<String> = (0..height)
            .map(|row| {
                (0..width)
                    .map(|column| buf[(column, row)].symbol().to_string())
                    .collect::<String>()
            })
            .collect();
        let sample = rows
            .iter()
            .position(|row| row.contains("fn greet(name: &str)"))
            .unwrap_or_else(|| panic!("no sample at {width}:\n{}", rows.join("\n")));
        let list = rows
            .iter()
            .position(|row| row.contains("base16-ocean-dark (current)"))
            .unwrap();
        let column = rows[sample].find("fn greet").unwrap();
        if width == 120 {
            assert!(sample < list, "{}", rows.join("\n"));
            assert!(column > FILTER.len(), "{}", rows.join("\n"));
        } else {
            assert!(sample > list && column < 10, "{}", rows.join("\n"));
        }
    }
    let lines = preview_lines(80);
    assert_eq!(lines.len(), PREVIEW_ROWS.len());
    assert!(lines[0].spans.len() > 4, "highlighted: {:?}", lines[0]);
}

#[test]
fn resizing_keeps_the_selection_visible_and_pages_by_the_painted_list() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    use ratatui::style::{Color, Modifier, Style};

    let (mut picker, events) = picker("1337");
    let paint = |picker: &ThemePicker, area| {
        let mut buf = Buffer::empty(area);
        buf.set_style(area, Style::default().bg(Color::Magenta));
        picker.render(area, &mut buf);
        buf
    };
    let short = Rect::new(3, 2, 40, 13);
    let buf = paint(&picker, short);
    let selected = buf
        .area
        .positions()
        .find(|p| buf[*p].symbol() == "›")
        .unwrap();
    assert_eq!(buf[selected].bg, Color::Magenta);
    assert!(buf[selected].modifier.contains(Modifier::BOLD));
    assert!(buf.content.iter().any(|cell| cell.symbol() == "+"));
    press(&mut picker, KeyCode::PageDown);
    let short_step = picker.list.selected_index().unwrap();
    assert!(short_step > 0 && short_step < 8);

    let tall = Rect::new(3, 2, 110, 32);
    paint(&picker, tall);
    press(&mut picker, KeyCode::PageDown);
    let selected = picker.list.selected_index().unwrap();
    assert!(selected > short_step + 8);
    let expected = picker.names[selected].clone();

    let buf = paint(&picker, short);
    let arrow = buf
        .area
        .positions()
        .find(|p| buf[*p].symbol() == "›")
        .unwrap();
    let mut mouse = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: arrow.x,
        row: arrow.y,
        modifiers: KeyModifiers::NONE,
    };
    let mut targets = Vec::new();
    picker.hover_targets(&mut targets);
    assert!(targets.iter().any(|r| r.contains(arrow)));
    assert_eq!(picker.pointer_key(mouse), None);
    mouse.kind = MouseEventKind::Up(MouseButton::Left);
    let key = picker.pointer_key(mouse).unwrap();
    press(&mut picker, key);
    assert_eq!(saved(&events), [AppearanceEvent::ThemeSaved(expected)]);
}

#[test]
fn filtering_to_one_theme_keeps_the_complete_wrapped_preview() {
    let (mut picker, _) = picker("ansi");
    for ch in "zenburn".chars() {
        press(&mut picker, KeyCode::Char(ch));
    }
    let width = 22;
    let area = Rect::new(0, 0, width, picker.desired_height(width));
    let mut buf = Buffer::empty(area);
    picker.render(area, &mut buf);
    let text: String = buf.content.iter().map(|cell| cell.symbol()).collect();
    assert!(text.contains("› zenburn"));
    assert!(text.contains("// 42"));
    assert!(text.trim_end().ends_with('}'), "{text}");
}

#[test]
fn a_catalog_read_belongs_to_the_picker_that_requested_it() {
    crate::render::highlight::configure_theme(Some("dracula"), Ok(None));
    let (sender, _rx) = channel();
    let sender = AppEventSender::new(sender);
    let (mut cancelled, first) = ThemePicker::open(Some("dracula"), sender.clone());
    press(&mut cancelled, KeyCode::Esc);
    assert!(cancelled.is_complete());
    let (mut next, second) = ThemePicker::open(Some("dracula"), sender.clone());
    let respond = |id| CommandReply::Settings(SettingsReply::Themes(id, Ok(Default::default())));
    next.take_command_reply(respond(first.unwrap()));
    assert!(custom_themes().is_none());
    next.take_command_reply(respond(second.unwrap()));
    press(&mut next, KeyCode::Down);
    let preview = active_theme();
    assert_ne!(preview, theme_named("dracula"));
    next.take_command_reply(respond(first.unwrap()));
    assert_eq!(active_theme(), preview);
    assert!(ThemePicker::open(Some("dracula"), sender).1.is_none());
}
