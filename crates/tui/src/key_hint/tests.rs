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
