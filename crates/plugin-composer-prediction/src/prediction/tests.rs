use super::*;

#[test]
fn single_prediction_discards_empty_skip_and_oversized_text() {
    assert_eq!(parse(" \"go on\"  ", false), ["go on"]);
    assert!(parse("NO_PREDICTION", false).is_empty());
    assert!(parse(" ", false).is_empty());
    assert_eq!(parse(&"😀".repeat(250), false).len(), 1);
    assert!(parse(&"😀".repeat(251), false).is_empty());
    assert!(parse("$$SECRET_1$$", false).is_empty());
}

#[test]
fn alternatives_keep_four_distinct_messages_and_strip_preamble() {
    assert_eq!(parse("Possible guesses:\n1. Go on.\n2. GO ON!\n- Stop here\n3) Change course\n* Test it\nFifth option", true), ["Go on.","Stop here","Change course","Test it"]);
    assert!(parse("NO_PREDICTION\nTry something", true).is_empty());
}

#[test]
fn rejects_shell_and_slash_action_candidates_after_normalization() {
    for input in ["!git status", " /new", " `!run` ", "\"/exit\"", "\t!pwd"] {
        assert!(parse(input, false).is_empty(), "{input:?}");
    }
    assert_eq!(
        parse(
            "1. !git status\n2. /new\n3. Please check the tests\n4. Check /tmp/log",
            true
        ),
        ["Please check the tests", "Check /tmp/log"]
    );
}
