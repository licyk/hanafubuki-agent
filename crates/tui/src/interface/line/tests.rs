use super::*;

#[test]
fn clipping_keeps_the_display_cursor_and_never_emits_pasted_controls() {
    let left = "\x1b[36m\n🧭中";
    let text = format!("{left}文\t");
    assert_eq!(
        clip("Connecting", &text, left.len(), 6),
        ("🧭中文".into(), 4)
    );
    let (line, _) = clip("Connecting", &text, left.len(), 80);
    assert!(line.contains("↵🧭中文"));
    assert!(!line.chars().any(char::is_control));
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
