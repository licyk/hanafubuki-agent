// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::TextArea;

#[test]
fn word_motion_and_kills_respect_cjk_and_identifier_separators() {
    let mut t = TextArea::new();
    t.insert_str("foo.bar你好");
    for word in ["好", "你", "bar", ".", "foo"] {
        let start = t.beginning_of_previous_word();
        assert_eq!(&t.text()[start..], word);
        t.delete_backward_word();
    }
    t.insert_str("你a.b");
    t.set_cursor(0);
    t.delete_forward_word();
    assert_eq!(t.text(), "a.b");
    t.delete_forward_word();
    assert_eq!(t.text(), ".b");
}

#[test]
fn thai_backspace_removes_marks_but_respects_elements_and_other_graphemes() {
    let mut t = TextArea::new();
    t.insert_str("ที่");
    t.delete_backward(1);
    assert_eq!(t.text(), "ที");
    t.delete_backward(1);
    assert_eq!(t.text(), "ท");
    t.insert_element("ที่");
    t.delete_backward(1);
    assert_eq!(t.text(), "ท");
    t.insert_str("e\u{301}👨‍👩‍👧‍👦");
    t.delete_backward(2);
    assert_eq!(t.text(), "ท");
}
