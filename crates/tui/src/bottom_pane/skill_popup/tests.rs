// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use super::*;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

fn mention_item(index: usize) -> MentionItem {
    MentionItem {
        display_name: format!("Mention {index:02}"),
        description: Some(format!("Description {index:02}")),
        insert_text: format!("$mention-{index:02}"),
        search_terms: vec![format!("mention-{index:02}")],
        path: Some(format!("skill://mention-{index:02}")),
        category_tag: Some("[Skill]".to_string()),
        sort_rank: 1,
    }
}

fn ranked_mention_item(
    display_name: &str,
    search_terms: &[&str],
    category_tag: &str,
    sort_rank: u8,
) -> MentionItem {
    MentionItem {
        display_name: display_name.to_string(),
        description: None,
        insert_text: format!("${display_name}"),
        search_terms: search_terms
            .iter()
            .map(|term| (*term).to_string())
            .collect(),
        path: None,
        category_tag: Some(category_tag.to_string()),
        sort_rank,
    }
}

fn named_mention_item(display_name: &str, search_terms: &[&str]) -> MentionItem {
    ranked_mention_item(display_name, search_terms, "[Skill]", /*sort_rank*/ 1)
}

fn plugin_mention_item(display_name: &str, search_terms: &[&str]) -> MentionItem {
    ranked_mention_item(display_name, search_terms, "[Plugin]", /*sort_rank*/ 0)
}

#[test]
fn filtered_mentions_preserve_results_beyond_popup_height() {
    let popup = SkillPopup::new((0..(MAX_POPUP_ROWS + 2)).map(mention_item).collect());

    let filtered_names: Vec<String> = popup
        .filtered_items()
        .into_iter()
        .map(|idx| popup.mentions[idx].display_name.clone())
        .collect();

    assert_eq!(
        filtered_names,
        (0..(MAX_POPUP_ROWS + 2))
            .map(|idx| format!("Mention {idx:02}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        popup.calculate_required_height(72),
        (MAX_POPUP_ROWS as u16) + 3
    );
}

fn render_popup(popup: &SkillPopup, width: u16) -> String {
    let area = Rect::new(0, 0, width, popup.calculate_required_height(width));
    let mut buf = Buffer::empty(area);
    popup.render(area, &mut buf);
    format!("{buf:?}")
}

#[test]
fn scrolling_mentions_shifts_rendered_window_snapshot() {
    let mut popup = SkillPopup::new((0..(MAX_POPUP_ROWS + 2)).map(mention_item).collect());

    for _ in 0..=MAX_POPUP_ROWS {
        popup.move_down();
    }

    insta::assert_snapshot!("skill_popup_scrolled", render_popup(&popup, /*width*/ 72));
}

#[test]
fn category_tags_distinguish_mentions_when_descriptions_hide() {
    let mut snapshots = Vec::new();
    for name in ["Shared", "Shared mention with a very long name"] {
        let mut popup = SkillPopup::new(
            [("[App]", 0), ("[Skill]", 1)]
                .into_iter()
                .map(|(tag, rank)| MentionItem {
                    description: Some("Secondary details".to_string()),
                    ..ranked_mention_item(name, &[], tag, rank)
                })
                .collect(),
        );
        popup.set_query("Shared");

        for width in [32, 72] {
            let rendered = render_popup(&popup, width);
            assert!(rendered.contains("[App]"), "{rendered}");
            assert!(rendered.contains("[Skill]"), "{rendered}");
            assert_eq!(rendered.contains("Secondary details"), width == 72);
            snapshots.push(format!("name={name:?}, width={width}\n{rendered}"));
        }
    }
    insta::assert_snapshot!("skill_popup_category_tags", snapshots.join("\n\n"));
}

#[test]
fn lowercase_expansion_preserves_match_ranking_and_highlighting() {
    let mut popup = SkillPopup::new(vec![
        named_mention_item("İx", &[]),
        named_mention_item("i\u{0307}x", &[]),
        named_mention_item("aİx", &[]),
        named_mention_item("ai\u{0307}x", &[]),
    ]);
    popup.set_query("\u{0307}x");

    // Each pair lowercases identically. The dot starts a contiguous match,
    // but not a prefix, even when it came from the expansion of 'İ'.
    assert_eq!(
        popup.filtered(),
        vec![
            (3, Some(vec![2, 3]), 0),
            (2, Some(vec![1, 2]), 0),
            (1, Some(vec![1, 2]), 0),
            (0, Some(vec![0, 1]), 0),
        ]
    );
    insta::assert_snapshot!(
        "skill_popup_lowercase_expansion",
        render_popup(&popup, /*width*/ 48)
    );
}

#[test]
fn display_name_match_sorting_beats_worse_secondary_search_term_matches() {
    let mut popup = SkillPopup::new(vec![
        named_mention_item("pr-review-triage", &["pr-review-triage"]),
        named_mention_item("prd", &["prd"]),
        named_mention_item("PR Babysitter", &["babysit-pr", "PR Babysitter"]),
        named_mention_item("Plugin Creator", &["plugin-creator", "Plugin Creator"]),
        named_mention_item(
            "Logging Best Practices",
            &["logging-best-practices", "Logging Best Practices"],
        ),
    ]);
    popup.set_query("pr");

    let filtered_names: Vec<String> = popup
        .filtered_items()
        .into_iter()
        .map(|idx| popup.mentions[idx].display_name.clone())
        .collect();

    assert_eq!(
        filtered_names,
        vec![
            "PR Babysitter".to_string(),
            "pr-review-triage".to_string(),
            "prd".to_string(),
            "Plugin Creator".to_string(),
            "Logging Best Practices".to_string(),
        ]
    );
}

#[test]
fn match_tier_precedes_preference_and_plugin_rank() {
    let mut popup = SkillPopup::new(vec![
        MentionItem {
            path: Some("plugin://github".to_owned()),
            ..plugin_mention_item("GitHub", &["github", "pull requests", "pr"])
        },
        MentionItem {
            insert_text: "$pr".to_owned(),
            ..named_mention_item("Review and triage", &["pr"])
        },
        named_mention_item("pr-review-triage", &["pr-review-triage"]),
        named_mention_item("prd", &["prd"]),
        named_mention_item("Plugin Creator", &["plugin-creator", "Plugin Creator"]),
        named_mention_item(
            "Logging Best Practices",
            &["logging-best-practices", "Logging Best Practices"],
        ),
        named_mention_item("PR Babysitter", &["babysit-pr", "PR Babysitter"]),
    ])
    .with_frequencies(HashMap::from([("plugin://github".to_owned(), 50)]));
    popup.set_query("pr");

    let filtered_items: Vec<(String, Option<String>)> = popup
        .filtered_items()
        .into_iter()
        .map(|idx| {
            (
                popup.mentions[idx].display_name.clone(),
                popup.mentions[idx].category_tag.clone(),
            )
        })
        .collect();

    assert_eq!(
        filtered_items,
        vec![
            ("Review and triage".to_string(), Some("[Skill]".to_string())),
            ("PR Babysitter".to_string(), Some("[Skill]".to_string())),
            ("pr-review-triage".to_string(), Some("[Skill]".to_string())),
            ("prd".to_string(), Some("[Skill]".to_string())),
            ("GitHub".to_string(), Some("[Plugin]".to_string())),
            ("Plugin Creator".to_string(), Some("[Skill]".to_string())),
            (
                "Logging Best Practices".to_string(),
                Some("[Skill]".to_string())
            ),
        ]
    );
}

#[test]
fn insert_and_close_labels_follow_the_rendered_skill_filter() {
    use ratatui::crossterm::event::{
        KeyCode, KeyModifiers, MouseButton::Left, MouseEvent, MouseEventKind::*,
    };
    let mut popup = SkillPopup::new(vec![mention_item(1)]);
    render_popup(&popup, 52);
    let mut actions = vec![];
    popup.state.controls.hover_targets(&mut actions);
    assert_eq!(actions.len(), 2);
    let event = |kind, idx: usize| MouseEvent {
        kind,
        column: actions[idx].right() - 1,
        row: actions[idx].y,
        modifiers: KeyModifiers::NONE,
    };
    for (i, key) in [KeyCode::Enter, KeyCode::Esc].into_iter().enumerate() {
        assert_eq!(popup.pointer_key(event(Down(Left), i)), None);
        assert_eq!(popup.pointer_key(event(Up(Left), i)), Some(key));
        assert_eq!(popup.pointer_key(event(Up(Left), i)), None);
    }
    assert_eq!(popup.pointer_key(event(Down(Left), 0)), None);
    popup.set_frequencies(Default::default());
    render_popup(&popup, 52);
    assert_eq!(popup.pointer_key(event(Up(Left), 0)), None);
}
