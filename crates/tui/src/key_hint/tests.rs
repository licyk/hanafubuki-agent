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
