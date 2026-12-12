use super::*;

#[test]
fn clipping_keeps_the_display_cursor_and_never_emits_pasted_controls() {
    let left = "\x1b[36m\n🧭中";
    let text = format!("{left}文\t");
    assert_eq!(
        clip("Connecting", &text, left.len(), 6, false),
        ("🧭中文".into(), 4)
    );
    let (line, _) = clip("Connecting", &text, left.len(), 80, false);
    assert!(line.contains("↵🧭中文"));
    assert!(!line.chars().any(char::is_control));
}

#[test]
fn pane_edits_reuse_the_prompt_width_and_follow_the_caret() {
    let stage = "Starting local daemon";
    let (prompt, _) = clip(stage, "", 0, 70, true);
    let text = "longer than the pane prompt · 中文 text";
    let (visible, cursor) = clip(stage, text, text.len(), 70, true);
    assert!(visible.ends_with("中文 text"));
    assert!(visible.width() <= prompt.width());
    assert_eq!(usize::from(cursor), visible.width());
    let (visible, cursor) = clip(stage, text, 0, 34, true);
    assert!(visible.starts_with("longer"));
    assert_eq!(cursor, 0);
}

#[test]
fn a_row_started_near_the_right_edge_leaves_no_wrap_or_cursor_drift() {
    let mut terminal = vt100::Parser::new(5, 32, 0);
    terminal.process(b"old line\r\nshell-position> ");
    let original = terminal.screen().contents();
    let cursor = terminal.screen().cursor_position();
    let mut row = Line::default();
    let mut out = Vec::new();
    row.write(&mut out, "Starting local daemon…  › ", 26)
        .unwrap();
    row.write(&mut out, "› 中", 2).unwrap();
    row.write(&mut out, "", 0).unwrap();
    terminal.process(&out);
    assert_eq!(terminal.screen().contents().trim_end(), original.trim_end());
    assert_eq!(terminal.screen().cursor_position(), cursor);
}

#[test]
fn redrawing_and_erasing_preserve_the_prompt_and_previous_lines() {
    let mut terminal = vt100::Parser::new(5, 80, 0);
    terminal.process(b"old line\r\nshell> ");
    let mut row = Line::default();
    let mut out = Vec::new();
    row.write(&mut out, "Preparing…  › 世界", 16).unwrap();
    row.write(&mut out, "› 中", 2).unwrap();
    row.write(&mut out, "", 0).unwrap();
    terminal.process(&out);
    assert_eq!(terminal.screen().contents().trim_end(), "old line\nshell>");
    assert_eq!(terminal.screen().cursor_position(), (1, 7));
}
