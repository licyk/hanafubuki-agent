use super::*;

fn group(title: &'static str, key: &str) -> Group {
    Group {
        title,
        entries: vec![Shortcut {
            key: key.to_string(),
            action: "does",
        }],
    }
}

fn plain(lines: &[Line<'static>]) -> Vec<String> {
    lines.iter().map(ToString::to_string).collect()
}

#[test]
fn three_short_groups_share_one_row_and_the_rest_stack() {
    let groups = [group("A", "a"), group("B", "b"), group("C", "c")];
    let wide = plain(&group_lines(&groups, 120));
    assert_eq!(wide.len(), 2, "{wide:?}");
    assert!(
        wide[1].contains('a') && wide[1].contains('b') && wide[1].contains('c'),
        "{wide:?}"
    );

    let narrow = plain(&group_lines(&groups, 8));
    for title in ["A", "B", "C"] {
        assert!(narrow.iter().any(|line| line == title), "{narrow:?}");
    }
}

#[test]
fn more_groups_fill_the_columns_that_fit() {
    // Seven short groups: all seven fit at a wide width, none side by side
    // at three columns wide.
    let groups: Vec<Group> = (0..7).map(|_| group("T", "k")).collect();
    let wide = plain(&group_lines(&groups, 200));
    assert_eq!(wide.len(), 2, "{wide:?}");
    let narrow = plain(&group_lines(&groups, 3));
    assert_eq!(narrow.len(), 20, "{narrow:?}");
}
