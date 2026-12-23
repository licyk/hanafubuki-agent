use super::model::{newest_listing_first, version_digits};

#[test]
fn version_digits_are_the_decimal_runs_of_an_id() {
    assert_eq!(version_digits("gpt-4o"), vec![4]);
    assert_eq!(version_digits("MiniMax-M3.1-Flash"), vec![3, 1]);
    assert_eq!(version_digits("MiniMax-M4"), vec![4]);
    assert_eq!(version_digits("claude-3-5-sonnet"), vec![3, 5]);
    assert_eq!(version_digits("plain-model"), Vec::<u64>::new());
}

#[test]
fn newest_listing_first_puts_a_newer_version_first_and_unversioned_ids_last() {
    let ids = [
        "MiniMax-M2",
        "MiniMax-M3.1-Flash",
        "MiniMax-M4",
        "MiniMax-M3",
        "MiniMax-M2.7",
        "shared-model",
        "MiniMax-M4",
    ]
    .into_iter()
    .map(str::to_string);

    let ordered = newest_listing_first(ids);

    assert_eq!(
        ordered,
        vec![
            "MiniMax-M4",
            "MiniMax-M4",
            "MiniMax-M3.1-Flash",
            "MiniMax-M3",
            "MiniMax-M2.7",
            "MiniMax-M2",
            "shared-model",
        ]
    );
}

#[test]
fn newest_listing_first_keeps_ids_without_digits_in_their_original_order() {
    let ids = ["b-model", "a-model", "c-model"]
        .into_iter()
        .map(str::to_string);

    assert_eq!(
        newest_listing_first(ids),
        vec!["b-model", "a-model", "c-model"]
    );
}
