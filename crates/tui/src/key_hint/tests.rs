use super::*;

/// A key reads as the key among dimmed text: bold, and not dim itself.
#[test]
fn a_key_is_bold_and_never_dim() {
    let span: Span<'static> = plain(KeyCode::Esc).into();
    assert_eq!(span.content, "esc");
    assert!(span.style.add_modifier.contains(Modifier::BOLD));
    assert!(!span.style.add_modifier.contains(Modifier::DIM));
    assert!(span.style.sub_modifier.contains(Modifier::DIM));
}

/// One hint emphasises its keys and dims its action, the keys first.
#[test]
fn a_hint_emphasises_the_keys_and_dims_the_action() {
    let spans = hint_spans("esc", "to interrupt");
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[0].content, "esc");
    assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(spans[1].content, " to interrupt");
    assert!(spans[1].style.add_modifier.contains(Modifier::DIM));
    assert!(!spans[1].style.add_modifier.contains(Modifier::BOLD));
}

/// A combined label is emphasised whole, as Codex emphasises it: `v/V` is
/// one key label, not two.
#[test]
fn a_combined_label_is_one_emphasised_span() {
    let spans = key_label_spans("arrows/hjkl/w/b/e");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].content, "arrows/hjkl/w/b/e");
    assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
}

/// A written-out hint line names each of its keys the same way, so a
/// surface that wrote `enter save · esc cancel` needs no styling of its own.
#[test]
fn a_written_hint_line_emphasises_each_of_its_keys() {
    let line = hint_line("enter save · esc cancel");
    let contents: Vec<&str> = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(contents, vec!["enter", " save", " · ", "esc", " cancel"]);
    for key in [0, 3] {
        assert!(line.spans[key].style.add_modifier.contains(Modifier::BOLD));
    }
    for action in [1, 4] {
        assert!(line.spans[action]
            .style
            .add_modifier
            .contains(Modifier::DIM));
    }
}

/// A part that is only a key stays one emphasised span: `esc` alone is not
/// a key called `esc` with an empty action.
#[test]
fn a_part_of_keys_alone_is_keys_alone() {
    let line = hint_line("esc");
    assert_eq!(line.spans.len(), 1);
    assert!(line.spans[0].style.add_modifier.contains(Modifier::BOLD));
}

/// Prose a surface writes beside its hints is no key: `models.dev` takes no
/// emphasis, so a sentence cannot be mistaken for a chord.
#[test]
fn prose_beside_the_hints_stays_dim() {
    let line =
        hint_line("enter choose · esc back · models.dev can fill these: /config modelMetadata");
    let prose = line
        .spans
        .iter()
        .find(|span| span.content.starts_with("models.dev"))
        .expect("the sentence is kept");
    assert!(prose.style.add_modifier.contains(Modifier::DIM));
    assert!(!prose.style.add_modifier.contains(Modifier::BOLD));
    // The hints before it are still keys.
    assert!(line.spans[0].style.add_modifier.contains(Modifier::BOLD));
}

/// A surface that writes its hints after a label opens with the separator;
/// the label keeps its own style and the first hint is still a key.
#[test]
fn hints_written_after_a_label_start_with_their_keys() {
    let line = hint_line(" · ←/→ prompt · esc back");
    let contents: Vec<&str> = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(
        contents,
        vec![" · ", "←/→", " prompt", " · ", "esc", " back"]
    );
    assert!(line.spans[1].style.add_modifier.contains(Modifier::BOLD));
    assert!(line.spans[4].style.add_modifier.contains(Modifier::BOLD));
}

/// Hints pack whole into the rows a width allows: a row ends before the
/// hint that would not fit, so no key is ever cut from its action.
#[test]
fn hints_wrap_between_whole_hints() {
    let text = "enter resume · esc back · tab archived · ctrl + a archive · ctrl + c quit";
    let rows = hint_lines(text, 30);
    assert!(
        rows.len() > 1,
        "a 30-column surface needs more than one row"
    );
    for row in &rows {
        assert!(row.width() <= 30, "{} is wider than 30", row.width());
        let contents: Vec<&str> = row.spans.iter().map(|span| span.content.as_ref()).collect();
        // A chord reaches a row whole, as one span, never in pieces.
        for content in &contents {
            assert!(
                !content.trim_end().ends_with('+') && content.trim() != "+",
                "a chord is split: {contents:?}"
            );
        }
    }
    // Every hint is still there, once.
    let joined: String = rows
        .iter()
        .flat_map(|row| row.spans.iter())
        .map(|span| span.content.as_ref())
        .collect();
    assert_eq!(joined.matches("enter").count(), 1);
    assert_eq!(joined.matches("ctrl + c").count(), 1);
    assert!(joined.contains("quit"));
}

/// Everything that fits stays on one row, so a wide surface is unchanged.
#[test]
fn a_wide_surface_keeps_one_row() {
    let rows = hint_lines("enter resume · esc back", 80);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].width(),
        hint_line("enter resume · esc back").width()
    );
}

#[test]
fn a_long_hint_keeps_the_complete_key_and_continues_its_label() {
    let rows = hint_lines("enter resume · esc back", 5);
    assert!(rows.iter().all(|row| row.width() <= 5));
    assert_eq!(rows[0].to_string(), "enter");
    assert_eq!(
        rows.iter().map(Line::to_string).collect::<String>(),
        "enterresumeescback"
    );
}
